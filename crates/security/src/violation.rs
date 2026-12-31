//! What a call does against the rules.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use crate::policy::Persons;
use crate::preflight::Preflight;
use crate::{Confidentiality, Label, Principals};

const LIMIT: &str = "max_allowed_confidentiality";
const PERSONS: &str = "principal_mismatch";

/// One broken rule, with the texts for a person, for the model and for the log.
pub(crate) struct Violation {
    pub(crate) kind: &'static str,
    /// For the person who decides.
    pub(crate) question: String,
    /// For the model and the program.
    pub(crate) error: String,
    /// The kind in the result. The first rule of the Python version has none there.
    pub(crate) shown_kind: Option<&'static str>,
    pub(crate) reason: String,
    /// The kind in the log.
    logged_kind: &'static str,
}

impl Violation {
    /// The entry for the log. It has names and labels, and no arguments.
    pub(crate) fn entry(&self, preflight: &Preflight, tool: &str) -> JsonMap {
        let mut entry = entry(preflight, tool, self.logged_kind, &self.reason);
        if self.logged_kind != self.kind {
            entry.insert("subtype".to_owned(), self.kind.into());
        }
        entry
    }
}

/// An entry for the log.
pub(crate) fn entry(preflight: &Preflight, tool: &str, kind: &str, reason: &str) -> JsonMap {
    let labels = &preflight.labels;
    JsonMap::from_iter([
        ("type".to_owned(), Value::from(kind)),
        ("function".to_owned(), tool.into()),
        ("context_label".to_owned(), facts(&labels.context)),
        ("argument_label".to_owned(), facts(&labels.arguments)),
        ("effective_label".to_owned(), facts(&labels.effective())),
        ("reason".to_owned(), reason.into()),
    ])
}

fn facts(label: &Label) -> Value {
    json!(label.only_facts())
}

/// Finds all broken rules of a call.
pub(crate) fn find(preflight: &Preflight, tool: &str, accepts_untrusted: bool) -> Vec<Violation> {
    let labels = &preflight.labels;
    let mut found = Vec::new();
    if !accepts_untrusted && !labels.context.is_trusted() {
        found.push(Violation {
            kind: "untrusted_context",
            question: format!(
                "Tool '{tool}' is being called in an UNTRUSTED context. Approve to proceed despite possible untrusted influence."
            ),
            error: "Policy violation: Tool cannot be called in untrusted context".to_owned(),
            shown_kind: None,
            reason: "Context is UNTRUSTED and the tool does not accept untrusted input".to_owned(),
            logged_kind: "untrusted_context",
        });
    }
    if !accepts_untrusted && !labels.arguments.is_trusted() {
        found.push(Violation {
            kind: "untrusted_arguments",
            question: format!(
                "Tool '{tool}' would receive UNTRUSTED content resolved from a hidden variable. Approve to forward that content."
            ),
            error: "Policy violation: Tool cannot receive untrusted variable content".to_owned(),
            shown_kind: Some("untrusted_arguments"),
            reason: "Arguments resolve to UNTRUSTED content and the tool does not accept untrusted input".to_owned(),
            logged_kind: "untrusted_arguments",
        });
    }
    if let Err((kind, reason)) = check_reader(preflight) {
        found.push(Violation {
            kind,
            question: format!(
                "Tool '{tool}' violates confidentiality policy: {reason}. Approve to proceed anyway."
            ),
            error: format!("Policy violation: {reason}"),
            shown_kind: Some(kind),
            reason,
            logged_kind: "confidentiality_violation",
        });
    }
    found
}

/// May the tool get everything that the model saw, and the arguments? The model can write all of it into the arguments.
fn check_reader(preflight: &Preflight) -> Result<(), (&'static str, String)> {
    let label = preflight.labels.effective();
    let policy = &preflight.policy;
    if let Some(limit) = policy.limit.filter(|limit| label.confidentiality > *limit) {
        let name = |level: Confidentiality| level.as_str().to_uppercase();
        let reason = format!(
            "Cannot write {} data to {} destination (data exfiltration blocked)",
            name(label.confidentiality),
            name(limit)
        );
        return Err((LIMIT, reason));
    }
    if label.confidentiality != Confidentiality::UserIdentity {
        return Ok(());
    }
    let mismatch = |text: &str| Err((PERSONS, format!("USER_IDENTITY {text}")));
    let unknown = "source or destination principals are missing or invalid";
    let Some(source) = label.principals() else {
        return mismatch(unknown);
    };
    if preflight.is_security_tool {
        return Ok(());
    }
    match destination(preflight) {
        Some(readers) if source.is_part_of(readers) => Ok(()),
        Some(_) => mismatch("source principals are not authorized for the destination"),
        None => mismatch("destination does not declare an authorized principal set"),
    }
}

/// The persons who get what the tool gets. `None`: the program does not name them.
pub(crate) fn destination(preflight: &Preflight) -> Option<&Principals> {
    let policy = &preflight.policy;
    match &policy.persons {
        Persons::Valid(persons) if policy.limit == Some(Confidentiality::UserIdentity) => {
            Some(persons)
        }
        _ => None,
    }
}
