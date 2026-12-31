//! Reads messages that this run did not make: from a client, a history or a store.
//!
//! Nothing in such a message can make it trusted. Only the session can: it knows the contents that it had before, its references and
//! its open questions.

use std::collections::BTreeSet;

use agent_framework_core::types::{
    Arguments, Content, ContentKind, FunctionCall, Message, Result, Role,
};
use agent_framework_core::{Session, same_arguments};
use agent_framework_engine::pending_approvals;
use serde_json::Value;

use crate::claim::{SECURITY_LABEL, stored};
use crate::memory::{News, hashes, is_foreign, plain};
use crate::result::reference;
use crate::scope::Scope;
use crate::strict_json::{parse, parse_map};
use crate::variables::FUNCTION_NAME;
use crate::{Confidentiality, Integrity, Label, VariableReference, combine};

/// Results in results, in results. Nobody needs more of them.
const MOST_LEVELS: usize = 32;

/// Reads messages for one session.
pub(crate) struct Reader<'a> {
    scope: &'a Scope,
    /// The open questions of the session.
    questions: Vec<Content>,
    /// The conversation had a label before. Then the label knows the calls that the session asks about.
    is_restored: bool,
    pub(crate) news: News,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(scope: &'a Scope, session: &Session) -> Result<Self> {
        Ok(Self {
            scope,
            is_restored: scope.has_label()?,
            questions: pending_approvals(session)?.into_values().collect(),
            news: News::default(),
        })
    }

    /// Reads messages of strangers.
    pub(crate) fn strangers<'m>(
        &mut self,
        messages: impl IntoIterator<Item = &'m Message>,
    ) -> Result<()> {
        let messages: Vec<&Message> = messages.into_iter().collect();
        let label = self.labels_of(&messages)?;
        self.news.labels.push(label);
        self.cover(messages)
    }

    /// Notes messages that the label covers already.
    pub(crate) fn cover<'m>(
        &mut self,
        messages: impl IntoIterator<Item = &'m Message>,
    ) -> Result<()> {
        for message in messages {
            self.news.covered.extend(hashes(message)?);
        }
        Ok(())
    }

    /// Reads messages of a provider that the program trusts. Only what they say about themselves counts.
    pub(crate) fn provided(&mut self, message: &Message) -> Result<()> {
        self.claimed(message)?;
        self.cover([message])
    }

    /// Reads only what a message says about itself. The label does not cover the message then.
    pub(crate) fn claimed(&mut self, message: &Message) -> Result<()> {
        let claims = Claims::of(self.scope, message)?;
        self.news.labels.extend(claims.labels);
        Ok(())
    }

    /// The label of messages of strangers, without the ones that the session knows.
    pub(crate) fn labels_of(&self, messages: &[&Message]) -> Result<Label> {
        let mut unknown = Vec::new();
        for message in messages {
            if !self.is_known(message)? {
                unknown.push(*message);
            }
        }
        // A call in one message can belong to an answer in another one.
        let contents = unknown.iter().flat_map(|message| &message.contents);
        let calls: Vec<&Content> = contents.filter_map(|one| self.question(one)).collect();
        let labels = unknown.iter().map(|message| self.label(message, &calls));
        let labels: Vec<Label> = labels.collect::<Result<_>>()?;
        Ok(combine(&labels))
    }

    /// True when the label covers all contents of a message.
    pub(crate) fn is_known(&self, message: &Message) -> Result<bool> {
        let own: BTreeSet<String> = hashes(message)?.into_iter().collect();
        Ok(!own.is_empty() && self.scope.covers(&own)?)
    }

    fn label(&self, message: &Message, calls: &[&Content]) -> Result<Label> {
        let is_person = message.role == Role::USER || message.role == Role::SYSTEM;
        let claims = Claims::of(self.scope, message)?;
        let mut labels = claims.labels;
        let (mut has_data, mut has_foreign, mut has_control) = (false, false, false);
        let contents = message.contents.iter().zip(&claims.is_reference);
        for (content, is_reference) in contents {
            let question = self.question(content);
            let is_own_call = calls.iter().any(|call| is_same_call(call, content));
            let is_known = self.is_restored && (question.is_some() || is_own_call);
            if !is_known && has_arguments(question.unwrap_or(content)) {
                // The model can have written private data into them.
                labels.push(Label::new(Integrity::Trusted, Confidentiality::Private));
            }
            has_control |= question.is_some();
            if question.is_none() && !is_reference && !is_own_call {
                has_foreign |= is_foreign(content);
                has_data |= !matches!(content.kind, ContentKind::Usage(_));
            }
        }
        let has_reference = claims.is_reference.contains(&true);
        let is_trusted =
            (is_person && !has_foreign) || (!has_data && (has_reference || has_control));
        if !is_trusted {
            let confidentiality = if has_data {
                Confidentiality::Private
            } else {
                Confidentiality::Public
            };
            labels.push(Label::new(Integrity::Untrusted, confidentiality));
        }
        Ok(combine(&labels))
    }

    /// The call of the open question that a request or an answer of a person is about. `None`: the session did not ask exactly this.
    fn question(&self, content: &Content) -> Option<&Content> {
        let (id, call) = match &content.kind {
            ContentKind::ApprovalRequest(request) => (&request.id, Some(&*request.function_call)),
            ContentKind::ApprovalResponse(answer) => (&answer.id, answer.function_call.as_deref()),
            _ => return None,
        };
        let mut asked = self
            .questions
            .iter()
            .filter_map(Content::as_approval_request);
        let own_id = |call: &Content| call.as_function_call().and_then(|call| call.id.clone());
        let question = asked
            .clone()
            .find(|question| question.id == *id)
            .or_else(|| {
                let is_answer = content.as_approval_response().is_some();
                let is_meant = |call: &Content| is_answer && own_id(call).as_ref() == Some(id);
                asked.find(|question| is_meant(&question.function_call))
            })?;
        let own = &*question.function_call;
        let is_right =
            call.is_none_or(|call| is_same_call(own, call) && own_id(own) == own_id(call));
        is_right.then_some(own)
    }
}

fn has_arguments(content: &Content) -> bool {
    let call = content.as_function_call();
    match call.and_then(|call| call.arguments.as_ref()) {
        None => false,
        Some(Arguments::Map(map)) => !map.is_empty(),
        Some(Arguments::Text(text)) => parse_map(text).is_none_or(|map| !map.is_empty()),
    }
}

/// True for the same call with the same arguments. The framework id does not count.
fn is_same_call(one: &Content, other: &Content) -> bool {
    let (Some(own), Some(call)) = (one.as_function_call(), other.as_function_call()) else {
        return plain(one) == plain(other);
    };
    let arguments = |call: &FunctionCall| match &call.arguments {
        None => Some(serde_json::Map::new()),
        Some(Arguments::Map(map)) => Some(map.clone()),
        Some(Arguments::Text(text)) => parse_map(text),
    };
    let has_same_arguments = arguments(own)
        .zip(arguments(call))
        .is_some_and(|(own, call)| same_arguments(&own, &call));
    let has_same_name =
        (&own.call_id, &own.name, own.hosted) == (&call.call_id, &call.name, call.hosted);
    let mut other = plain(other);
    let mut one = plain(one);
    for content in [&mut one, &mut other] {
        if let Some(call) = content.as_function_call_mut() {
            call.arguments = None;
            call.id = None;
        }
    }
    // A text in another field would reach the model too.
    has_same_name && has_same_arguments && one == other
}

/// What the contents of a message say about themselves.
struct Claims {
    labels: Vec<Label>,
    /// For each content: it is only a reference of this session.
    is_reference: Vec<bool>,
}

impl Claims {
    fn of(scope: &Scope, message: &Message) -> Result<Self> {
        let mut labels = Vec::new();
        if let Some(claim) = message.additional_properties.get(SECURITY_LABEL) {
            labels.push(stored(claim));
        }
        let contents = message.contents.iter();
        let is_reference = contents.map(|content| look(scope, content, 0, &mut labels));
        Ok(Self {
            is_reference: is_reference.collect::<Result<_>>()?,
            labels,
        })
    }
}

/// Collects the claims of a content and of its parts. The answer is true for a content that has only references of this session.
fn look(scope: &Scope, content: &Content, level: usize, labels: &mut Vec<Label>) -> Result<bool> {
    if let Some(label) = own_reference(scope, content)? {
        labels.push(label);
        return Ok(true);
    }
    if let Some(claim) = content.additional_properties.get(SECURITY_LABEL) {
        labels.push(stored(claim));
    }
    let result = content.as_function_result();
    let Some((result, items)) = result.and_then(|result| Some((result, result.items.as_ref()?)))
    else {
        return Ok(false);
    };
    if items.is_empty() {
        return Ok(false);
    }
    if level >= MOST_LEVELS {
        labels.push(Label::strictest());
        return Ok(false);
    }
    let mut texts = Some(Vec::new());
    for item in items {
        let is_reference = look(scope, item, level + 1, labels)?;
        let text = item.as_text().filter(|_| is_reference);
        texts = texts.zip(text).map(|(mut texts, text)| {
            texts.push(text);
            texts
        });
    }
    // The text beside the parts must say the same as the parts.
    let is_same = |texts: Vec<&str>| {
        result.result.as_ref().and_then(Value::as_str) == Some(&texts.join("\n"))
    };
    Ok(result.exception.is_none() && texts.is_some_and(is_same))
}

/// The label of a reference that this session made, and that nobody changed. The model cannot learn anything from it, so it is
/// trusted. But the model can send the hidden content, so its confidentiality counts.
fn own_reference(scope: &Scope, content: &Content) -> Result<Option<Label>> {
    let Some(text) = content
        .as_text()
        .filter(|text| text.contains(VariableReference::TYPE))
    else {
        return Ok(None);
    };
    let Some(value) = parse(text) else {
        return Ok(None);
    };
    let Some(id) = value.get("variable_id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let store = scope.variables();
    let Some(variable) = store.get(id)? else {
        return Ok(None);
    };
    let origin = store.metadata(id)?;
    let origin = origin
        .as_ref()
        .and_then(|origin| origin.get(FUNCTION_NAME)?.as_str());
    let Some(tool) = origin.filter(|tool| !tool.is_empty()) else {
        return Ok(None);
    };
    let expected = reference(id.to_owned(), &variable.label, tool);
    let is_same_text = expected.as_text().and_then(parse) == Some(value);
    let mut other = content.clone();
    other.kind = expected.kind.clone();
    Ok((is_same_text && other == expected).then(|| Label {
        integrity: Integrity::Trusted,
        ..variable.label.only_facts()
    }))
}
