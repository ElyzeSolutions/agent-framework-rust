//! What the label of a conversation covers already.
//!
//! The session keeps a hash of each content that is in the label. A history or a client can give the content back later, also after a
//! restart, and it changes nothing then. Everything else counts as a text of a stranger. The hashes say nothing without the label, so
//! they are useless when it is lost.

use std::collections::BTreeSet;

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{
    Content, ContentKind, ContinuationToken, Error, ErrorKind, JsonMap, Message, Result, Role,
};
use serde_json::{Value, json};

use crate::claim::SECURITY_LABEL;
use crate::digest::Digest;
use crate::scope::{
    CONTEXT_LABEL, Scope, decode, encode, label_of, put_label, section, section_mut,
};
use crate::{Label, combine};

const COVERED: &str = "history_reconstruction_coverage";
const CONVERSATIONS: &str = "service_continuation_identity";

/// How many conversations of a service a session knows. A service can give each answer a new id.
const MOST_CONVERSATIONS: usize = 64;

const UNKNOWN_CONVERSATION: &str =
    "Cannot reconstruct service-managed history without an authoritative FIDES context label.";

/// What a new part of a conversation changes.
#[derive(Default)]
pub(crate) struct News {
    pub(crate) labels: Vec<Label>,
    /// The hashes of the contents that these labels cover.
    pub(crate) covered: BTreeSet<String>,
    /// The hashes of the conversations at the service that go on from here.
    pub(crate) conversations: Vec<String>,
}

impl Scope {
    /// True when the conversation has a label. Without one, nothing is known about its messages.
    pub(crate) fn has_label(&self) -> Result<bool> {
        self.look(|state| Ok(state.contains_key(CONTEXT_LABEL)))
    }

    /// True when the label covers all these hashes.
    pub(crate) fn covers(&self, hashes: &BTreeSet<String>) -> Result<bool> {
        self.look(|state| {
            let covered = section(state, COVERED)?;
            let covered = covered.filter(|_| state.contains_key(CONTEXT_LABEL));
            Ok(covered.is_some_and(|covered| hashes.iter().all(|hash| covered.contains_key(hash))))
        })
    }

    /// Makes the label stricter, and remembers what it covers now. Both happen in one step, so no hash is there without its label.
    pub(crate) fn learn(&self, news: News) -> Result<Label> {
        self.change(|state| {
            if !state.contains_key(CONTEXT_LABEL) {
                forget(state);
            }
            join(state, news)
        })
    }

    /// The same in the middle of a run. Then the conversation has a label. When it is lost, nobody knows what the model saw.
    pub(crate) fn learn_more(&self, news: News) -> Result<Label> {
        self.change(|state| {
            check_not_lost(state)?;
            join(state, news)
        })
    }

    /// Remembers that the label covers these hashes too. The label stays as it is, so nobody reads its list of persons here: a host
    /// can call this for each answer of a long conversation.
    pub(crate) fn cover(&self, hashes: BTreeSet<String>) -> Result<()> {
        if hashes.is_empty() {
            return Ok(());
        }
        self.change(|state| {
            check_not_lost(state)?;
            add_covered(state, hashes)
        })
    }

    /// Allows a conversation of the service only when the label covers it. Nobody here can see its messages.
    pub(crate) fn check_conversation(&self, options: &ChatOptions) -> Result<()> {
        // Another option of the client can continue something too. Then both are empty, and nobody knows what it is.
        let id = options.conversation_id.as_deref().map(of_conversation);
        let token = options.continuation_token.as_ref().map(of_token);
        let wanted: Vec<String> = id.into_iter().chain(token).collect();
        let is_known = !wanted.is_empty()
            && self.look(|state| {
                let known = conversations(state);
                let has_all = wanted.iter().all(|wanted| known.contains(wanted));
                Ok(has_all && state.contains_key(CONTEXT_LABEL))
            })?;
        if is_known {
            return Ok(());
        }
        self.forget_without_label()?;
        Err(Error::new(
            ErrorKind::MiddlewareFailure,
            UNKNOWN_CONVERSATION,
        ))
    }

    /// Refuses messages of a conversation that the service has, when its label is lost.
    pub(crate) fn check_label(&self, has_service_conversation: bool) -> Result<()> {
        if has_service_conversation && !self.has_label()? {
            return Err(Error::new(
                ErrorKind::MiddlewareFailure,
                UNKNOWN_CONVERSATION,
            ));
        }
        Ok(())
    }

    fn forget_without_label(&self) -> Result<()> {
        let is_stale = self.look(|state| {
            let has_notes = state.contains_key(COVERED) || state.contains_key(CONVERSATIONS);
            Ok(has_notes && !state.contains_key(CONTEXT_LABEL))
        })?;
        if !is_stale {
            return Ok(());
        }
        self.change(|state| {
            forget(state);
            Ok(())
        })
    }
}

fn check_not_lost(state: &JsonMap) -> Result<()> {
    if state.contains_key(CONTEXT_LABEL) {
        return Ok(());
    }
    let text = "The security label of the conversation is lost during a run.";
    Err(Error::new(ErrorKind::MiddlewareFailure, text))
}

fn add_covered(state: &mut JsonMap, hashes: BTreeSet<String>) -> Result<()> {
    let covered = section_mut(state, COVERED)?;
    covered.extend(hashes.into_iter().map(|hash| (hash, true.into())));
    Ok(())
}

/// Removes the notes of a label that is lost.
fn forget(state: &mut JsonMap) {
    state.remove(COVERED);
    state.remove(CONVERSATIONS);
}

fn join(state: &mut JsonMap, news: News) -> Result<Label> {
    let old = label_of(state)?;
    let label = combine(std::iter::once(&old).chain(&news.labels));
    add_covered(state, news.covered)?;
    if !news.conversations.is_empty() {
        let mut known = conversations(state);
        known.retain(|one| !news.conversations.contains(one));
        known.extend(news.conversations);
        let excess = known.len().saturating_sub(MOST_CONVERSATIONS);
        known.drain(..excess);
        state.insert(CONVERSATIONS.to_owned(), encode(&known)?);
    }
    put_label(state, &label)?;
    Ok(label)
}

/// An entry of another form knows no conversation.
fn conversations(state: &JsonMap) -> Vec<String> {
    let known = state.get(CONVERSATIONS);
    let known = known.and_then(|known| decode(known, CONVERSATIONS).ok());
    known.unwrap_or_default()
}

pub(crate) fn of_conversation(id: &str) -> String {
    let mut digest = Digest::default();
    digest.text("conversation_id");
    digest.text(id);
    digest.hex()
}

pub(crate) fn of_token(token: &ContinuationToken) -> String {
    let mut digest = Digest::default();
    digest.text("continuation_token");
    digest.map(&token.0);
    digest.hex()
}

/// True when the role alone does not say that the program or the person wrote the message.
fn needs_hash(message: &Message) -> bool {
    let is_person = message.role == Role::USER || message.role == Role::SYSTEM;
    !is_person || message.contents.iter().any(is_foreign)
}

/// A content that nobody types: a result, a question about a tool, or something that this version does not know.
pub(crate) fn is_foreign(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::FunctionResult(_)
            | ContentKind::CodeInterpreterResult(_)
            | ContentKind::ImageGenerationResult(_)
            | ContentKind::McpResult(_)
            | ContentKind::SearchResult(_)
            | ContentKind::ShellResult(_)
            | ContentKind::ShellOutput(_)
            | ContentKind::ComputerResult(_)
            | ContentKind::ApprovalRequest(_)
            | ContentKind::ApprovalResponse(_)
            | ContentKind::Other(_)
    )
}

/// The hashes of the contents that a session must remember. A history can split or join messages, so each content has its own one.
///
/// A hash has the role, the name of the author, and the content with the claims about it. It has no other property: each store and each
/// transport adds some.
pub(crate) fn hashes(message: &Message) -> Result<Vec<String>> {
    if !needs_hash(message) {
        return Ok(Vec::new());
    }
    all_hashes(message)
}

/// The hashes of all contents. A message without a content has one too, because it can still make a claim.
pub(crate) fn all_hashes(message: &Message) -> Result<Vec<String>> {
    if message.contents.is_empty() {
        return Ok(vec![hash(message, &Value::Null)]);
    }
    let contents = message.contents.iter().map(|content| {
        let content = serde_json::to_value(plain(content)).map_err(|error| {
            let text = "A message has no JSON form.";
            Error::new(ErrorKind::MiddlewareFailure, text).with_source(error)
        })?;
        Ok(hash(message, &content))
    });
    contents.collect()
}

fn hash(message: &Message, content: &Value) -> String {
    let mut digest = Digest::default();
    digest.text(message.role.as_str());
    digest.value(&json!(message.author_name));
    digest.value(&json!(message.additional_properties.get(SECURITY_LABEL)));
    digest.value(content);
    digest.hex()
}

/// The content without the notes of a transport.
pub(crate) fn plain(content: &Content) -> Content {
    let mut plain = content.clone();
    clean(&mut plain);
    plain
}

fn clean(content: &mut Content) {
    let claim = content.additional_properties.remove(SECURITY_LABEL);
    content.additional_properties.clear();
    let claim = claim.map(|claim| (SECURITY_LABEL.to_owned(), claim));
    content.additional_properties.extend(claim);
    match &mut content.kind {
        ContentKind::FunctionResult(result) => {
            result.items.iter_mut().flatten().for_each(clean);
        }
        ContentKind::ApprovalRequest(request) => clean(&mut request.function_call),
        ContentKind::ApprovalResponse(response) => {
            response
                .function_call
                .iter_mut()
                .for_each(|call| clean(call));
        }
        _ => {}
    }
}
