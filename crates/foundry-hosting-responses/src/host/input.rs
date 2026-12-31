//! The input of a turn: its form, and the answers to questions of the agent.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_core::types::{Content, ContentKind, JsonMap, Message, Role};
use agent_framework_foundry_hosting::{
    Disallowed, OpenApprovals, ParsedAgentRequest, UriPolicy, waiting_approvals,
};
use serde_json::Value;

use super::decisions;
use crate::convert::{
    Questions, answered_call, approval_id, call_id, check_file_size, filled, input_messages,
    kind_of, not_open, text,
};
use crate::failure::{Failure, Result};
use crate::server::Exchange;
use crate::store::ResponseStore;

/// Looks at the raw input before anything starts.
pub(super) fn check_items(input: Option<&Value>, is_default: bool) -> Result<()> {
    let items = input.and_then(Value::as_array);
    let items = items.into_iter().flatten();
    let files = items
        .clone()
        .filter_map(|item| item.get("content")?.as_array());
    for part in files.flatten() {
        if let Some(data) = part.get("file_data").and_then(Value::as_str) {
            check_file_size(data)?;
        }
    }
    if !is_default {
        return Ok(());
    }
    for item in items {
        let item = item.as_object();
        let item =
            item.ok_or_else(|| Failure::prompt("Each Responses input item must be an object."))?;
        check_default(item)?;
    }
    Ok(())
}

/// Checks an item for a host without a parser.
pub(super) fn check_default(item: &JsonMap) -> Result<()> {
    let is_text = item.get("type").is_none_or(Value::is_string);
    match kind_of(item) {
        "message" if is_text => {
            if text(item, "role") != Some("user") {
                return Err(Failure::prompt(
                    "The default Responses input accepts only user-role messages. Supply parse_input to accept other roles.",
                ));
            }
            let item = Value::Object(item.clone());
            UriPolicy::default().check_items(vec![item], Disallowed::Refuse)?;
            Ok(())
        }
        "mcp_approval_request" | "mcp_approval_response" => Ok(()),
        _ => Err(Failure::prompt(
            "The default Responses input accepts only user messages and approval replies. Supply parse_input to accept other input \
             items, such as the result of a tool that the caller runs.",
        )),
    }
}

fn is_approval(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::ApprovalRequest(_) | ContentKind::ApprovalResponse(_)
    )
}

/// The messages with only the contents that fit.
fn only(messages: &[Message], keep: impl Fn(&Content) -> bool) -> Vec<Message> {
    let mut kept = messages.to_vec();
    kept.retain_mut(|message| {
        let before = message.contents.len();
        message.contents.retain(&keep);
        before == message.contents.len() || !message.contents.is_empty()
    });
    kept
}

/// The input after the check against the session.
#[derive(Debug, Default)]
pub(super) struct Input {
    /// What the agent gets.
    pub(super) messages: Vec<Message>,
    /// What the parser made of it, without approvals.
    pub(super) parsed: Option<Vec<Message>>,
    /// The answers to questions, for the log.
    pub(super) decisions: Vec<JsonMap>,
}

impl Input {
    /// True when the caller answers questions of the agent.
    pub(super) fn is_answer(&self) -> bool {
        !self.decisions.is_empty()
    }
}

/// What a turn needs to read its input.
pub(super) struct Reader<'a> {
    pub(super) exchange: &'a Exchange,
    pub(super) store: &'a Arc<dyn ResponseStore>,
    pub(super) parsed: Option<&'a ParsedAgentRequest>,
    /// The model also gets the questions of tools that run at a service, because nobody else keeps them.
    pub(super) with_hosted: bool,
}

impl Reader<'_> {
    /// The answers to questions in the input.
    pub(super) fn answers(&self) -> impl Iterator<Item = &JsonMap> {
        let items = self.exchange.items.iter();
        items.filter(|item| kind_of(item) == "mcp_approval_response")
    }

    /// Checks the form of the answers. They all come together, and nothing else comes with them.
    pub(super) fn check_answers(&self) -> Result<()> {
        let mut ids = BTreeSet::new();
        for answer in self.answers() {
            let id = filled(answer, "approval_request_id");
            let id = id.filter(|_| answer.get("approve").is_some_and(Value::is_boolean));
            let id = id.ok_or_else(|| {
                Failure::prompt("An approval reply requires its exact ID and a boolean decision.")
            })?;
            if !ids.insert(id) {
                return Err(duplicate());
            }
        }
        let is_question =
            |item: &JsonMap| kind_of(item) == "message" && text(item, "role") == Some("user");
        let parsed = self.parsed.map(|parsed| parsed.messages.as_slice());
        let of_user = parsed.unwrap_or_default().iter();
        let of_user = of_user.filter(|message| message.role == Role::USER);
        let mut contents = of_user.flat_map(|message| &message.contents);
        let has_words = contents.any(|it| !is_approval(it) && it.as_function_result().is_none());
        if self.exchange.items.iter().any(is_question) || has_words {
            return Err(Failure::prompt(
                "Pending approval replies cannot be mixed with new input.",
            ));
        }
        if !self.exchange.mode.stored {
            return Err(Failure::prompt(
                "Approval continuation requires store=true.",
            ));
        }
        Ok(())
    }

    /// A caller must not give the result of a call that waits for a yes.
    pub(super) fn check_results(&self, session: Option<&Session>) -> Result<()> {
        let (Some(parsed), Some(session)) = (self.parsed, session) else {
            return Ok(());
        };
        let contents = parsed.messages.iter().flat_map(|it| &it.contents);
        let results: BTreeSet<String> = contents.filter_map(answered_call).collect();
        if results.is_empty() {
            return Ok(());
        }
        let pending = waiting_approvals(session)?;
        let calls = pending.iter().filter_map(Content::as_approval_request);
        let mut calls = calls.filter_map(|request| call_id(&request.function_call));
        if calls.any(|id| results.contains(&id)) {
            return Err(Failure::prompt(
                "A tool call that waits for approval cannot be answered with a tool result.",
            ));
        }
        Ok(())
    }

    /// The input as messages. The caller only says yes or no, and the call comes from the session.
    pub(super) async fn read(&self, session: Option<&Session>) -> Result<Input> {
        let items = &self.exchange.items;
        if self.parsed.is_none() {
            items.iter().try_for_each(check_default)?;
        }
        let asked: Vec<String> = items
            .iter()
            .filter_map(|item| match kind_of(item) {
                "mcp_approval_response" => text(item, "approval_request_id"),
                "mcp_approval_request" => text(item, "id"),
                _ => None,
            })
            .map(str::to_owned)
            .collect();
        let mut questions = Questions {
            answered: decisions::answered(session)?,
            session,
            ..Questions::default()
        };
        let mut decided = Vec::new();
        if !asked.is_empty() {
            let session = session.ok_or_else(|| {
                Failure::prompt("Approval continuation requires a stored native session.")
            })?;
            let open = OpenApprovals::of(session)?;
            questions.ids = self.native_ids(&asked, session, &open).await?;
            questions.open = waiting_approvals(session)?;
            self.check_batch(&questions.ids, &open)?;
            let user = self.exchange.context.user_id.as_deref();
            let id = &self.exchange.id;
            decided = decisions::candidates(&open, self.answers(), &questions.ids, id, user);
        }
        let Some(parsed) = self.parsed else {
            return Ok(Input {
                messages: input_messages(items, &questions, self.with_hosted)?,
                parsed: None,
                decisions: decided,
            });
        };
        let controls = items.iter().filter(|item| {
            let kind = kind_of(item);
            matches!(kind, "mcp_approval_request" | "mcp_approval_response")
        });
        let controls: Vec<JsonMap> = controls.cloned().collect();
        let mut messages = input_messages(&controls, &questions, self.with_hosted)?;
        // A parser cannot say yes for the caller.
        let own = only(&parsed.messages, |content| !is_approval(content));
        messages.extend(own.iter().cloned());
        Ok(Input {
            messages,
            parsed: Some(own),
            decisions: decided,
        })
    }

    /// The id of the agent for each id of the caller. The stored item, the open question and the last id for it must all fit.
    async fn native_ids(
        &self,
        asked: &[String],
        session: &Session,
        open: &OpenApprovals,
    ) -> Result<BTreeMap<String, String>> {
        let stored = self.store.items(&self.exchange.owner, asked).await;
        let stored = stored.map_err(|error| Failure::internal(error.into()))?;
        let mut ids = BTreeMap::new();
        for (id, item) in asked.iter().zip(stored) {
            let item = item.filter(|item| {
                kind_of(item) == "mcp_approval_request" && text(item, "id") == Some(id)
            });
            let item = item.ok_or_else(|| not_open(id))?;
            let question = |native: &str| {
                let (request, occurrence) = open.get(native)?;
                Some((request.clone(), occurrence.to_owned()))
            };
            let native = approval_id(&item, session, question)?;
            // Only the last id that the caller got opens the question, and only until the first answer.
            let known = open.find(id).and_then(|(it, _)| it.as_approval_request());
            if known.is_none_or(|known| known.id != native) {
                return Err(not_open(id));
            }
            ids.insert(id.clone(), native);
        }
        Ok(ids)
    }

    fn check_batch(&self, ids: &BTreeMap<String, String>, open: &OpenApprovals) -> Result<()> {
        let answers = self.answers();
        let answers = answers.filter_map(|answer| ids.get(text(answer, "approval_request_id")?));
        let answers: Vec<&str> = answers.map(String::as_str).collect();
        let answered: BTreeSet<&str> = answers.iter().copied().collect();
        if answered.len() != answers.len() {
            return Err(duplicate());
        }
        if !answers.is_empty() && answered != open.ids().collect() {
            return Err(Failure::prompt(
                "Answer exactly the complete pending approval request batch that was issued.",
            ));
        }
        Ok(())
    }
}

fn duplicate() -> Failure {
    Failure::prompt("Duplicate approval replies are not allowed.")
}
