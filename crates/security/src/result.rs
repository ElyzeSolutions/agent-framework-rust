//! Labels the result of a tool, and hides what the model must not see.

use agent_framework_core::types::{Content, ContentKind, JsonMap, Result};
use serde_json::{Value, json};

use crate::claim::{SECURITY_LABEL, restrict};
use crate::facts::Origin;
use crate::variables::FUNCTION_NAME;
use crate::{Integrity, Label, PRINCIPALS, ResultLabels, Scope, VariableReference, combine};

/// The mark of a reference in the place of a content.
pub(crate) const REFERENCE_MARK: &str = "_variable_reference";

/// Names that only the framework uses. A tool that writes them gets nothing for it.
const MARKS: [&str; 5] = [
    REFERENCE_MARK,
    "_security_label_authoritative",
    "_security_label_authoritative_confidentiality",
    "_security_label_validated_principals",
    "_inspect_variable_error",
];

/// How the results of one call get their labels.
pub(crate) struct Labeler<'a> {
    pub(crate) scope: &'a Scope,
    pub(crate) tool: &'a str,
    /// The label of a content that has no other one.
    pub(crate) usual: &'a Label,
    /// The label of the arguments. No label of the framework is looser.
    pub(crate) arguments: &'a Label,
    /// Labels that the framework knows.
    pub(crate) known: &'a ResultLabels,
    /// Texts of the program that go behind the result.
    pub(crate) guidance: &'a [String],
    pub(crate) hides: bool,
    /// The conversation before the call. A tool of the program can lose the state while it runs.
    pub(crate) before: &'a Label,
}

impl Labeler<'_> {
    /// Gives each content its label, hides the untrusted ones, and makes the label of the conversation stricter. The answer has the
    /// label of all contents.
    pub(crate) fn label(&self, contents: Vec<Content>) -> Result<(Vec<Content>, Label)> {
        let mut shown = Vec::with_capacity(contents.len() + self.guidance.len());
        let (mut all, mut visible) = (Vec::new(), Vec::new());
        for content in contents {
            let (content, label, is_exposed) = self.one(content);
            let may_hide = self.hides && !is_exposed && !label.is_trusted();
            if may_hide && self.before.is_trusted() && self.scope.context_label()?.is_trusted() {
                shown.push(self.hide(&content, &label)?);
            } else {
                shown.push(with_label(content, &label));
                visible.push(label.clone());
            }
            all.push(label);
        }
        for text in self.guidance {
            let label = Label {
                integrity: Integrity::Trusted,
                ..self.usual.clone()
            };
            shown.push(with_label(Content::text(text), &label));
            visible.push(label.clone());
            all.push(label);
        }
        let result = if all.is_empty() {
            self.usual.clone()
        } else {
            combine(&all)
        };
        // A hidden content cannot give the model an instruction. But its confidentiality counts: the model can send it with a reference.
        let exposed = Label {
            integrity: combine(&visible).integrity,
            ..result.only_facts()
        };
        self.restrict(&exposed)?;
        Ok((shown, result))
    }

    /// The same for what a tool gives together with a question. Nothing is hidden: the person needs it for the answer. Only a person
    /// sees a request, and everything else goes to the model too.
    pub(crate) fn beside_question(&self, contents: Vec<Content>) -> Result<Vec<Content>> {
        let mut visible = Vec::new();
        let contents = contents.into_iter().map(|content| {
            let is_request = matches!(content.kind, ContentKind::ConsentRequest(_))
                || content.as_approval_request().is_some();
            if is_request {
                return content;
            }
            let (content, label, _) = self.one(content);
            visible.push(label.clone());
            with_label(content, &label)
        });
        let contents = contents.collect();
        if !visible.is_empty() {
            self.restrict(&combine(&visible).only_facts())?;
        }
        Ok(contents)
    }

    /// Joins a label into the one of the conversation, also when a tool lost the state.
    pub(crate) fn restrict(&self, label: &Label) -> Result<()> {
        self.scope
            .restrict(&combine([self.before, label]))
            .map(drop)
    }

    /// The content without marks, its label, and whether the framework shows it to the model on purpose.
    fn one(&self, mut content: Content) -> (Content, Label, bool) {
        let known = self.known.of(&content);
        for mark in MARKS {
            content.additional_properties.remove(mark);
        }
        let claim = content.additional_properties.remove(SECURITY_LABEL);
        if let Some(known) = known {
            if known.origin == Origin::Framework {
                return (content, known.label, true);
            }
            let label = combine([&known.label, self.arguments]);
            return (content, label, known.origin == Origin::Shown);
        }
        let mut label =
            claim.map_or_else(|| self.usual.clone(), |claim| restrict(self.usual, &claim));
        // A result in a result: what one part says counts for the whole.
        let parts = content.as_function_result();
        for part in parts
            .iter()
            .filter_map(|result| result.items.as_ref())
            .flatten()
        {
            let (_, inner, _) = self.one(part.clone());
            label = combine([&label, &inner]);
        }
        #[cfg(feature = "mcp")]
        let label = crate::mcp::with_persons(label, &content);
        (content, label, false)
    }

    fn hide(&self, content: &Content, label: &Label) -> Result<Content> {
        let value = match content.as_text() {
            Some(text) => Value::from(text),
            None => Value::Object(content.to_json()),
        };
        let origin = JsonMap::from_iter([
            (FUNCTION_NAME.to_owned(), self.tool.into()),
            ("original_type".to_owned(), content.type_name().into()),
        ]);
        let id = self.scope.variables().put(&value, label, Some(origin))?;
        tracing::info!(
            tool = self.tool,
            "Hid an untrusted result behind a reference."
        );
        Ok(reference(id, label, self.tool))
    }
}

/// The content that the model sees in the place of a hidden one.
pub(crate) fn reference(id: String, label: &Label, tool: &str) -> Content {
    let label = label.without_metadata();
    let reference = VariableReference::new(id, label.clone());
    let reference = reference.with_description(format!("Result from {tool}"));
    let mut content = Content::text(json!(reference).to_string());
    let mark = (REFERENCE_MARK.to_owned(), Value::Bool(true));
    content.additional_properties.extend([mark]);
    with_label(content, &label)
}

fn with_label(mut content: Content, label: &Label) -> Content {
    let label = (SECURITY_LABEL.to_owned(), json!(label));
    content.additional_properties.extend([label]);
    content
}

/// The label of a result without a claim.
pub(crate) fn usual(integrity: Integrity, parts: &Label, tool: &str, source: &str) -> Label {
    let mut label =
        Label::new(integrity, parts.confidentiality).with_metadata(JsonMap::from_iter([
            (FUNCTION_NAME.to_owned(), tool.into()),
            ("source".to_owned(), source.into()),
        ]));
    if let Some(principals) = parts.metadata.get(PRINCIPALS) {
        label
            .metadata
            .insert(PRINCIPALS.to_owned(), principals.clone());
    }
    label
}
