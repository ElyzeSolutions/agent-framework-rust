//! Work in the background at the service of the model.
//!
//! The host asks the service again and again until the answer is there. It saves the name of the work and each part before the caller
//! sees it, so a later start of the server can go on.

use std::time::Duration;

use agent_framework_core::types::{
    AgentResponse, ContentKind, ContinuationToken, JsonMap, Message,
};
use agent_framework_core::{Agent, ChatOptions, Delivery, RunRequest, Session};
use serde_json::{Value, json};

use super::decisions;
use super::publish::Publisher;
use super::session::{PROVIDER, ProviderState, value};
use super::turn::Turn;
use crate::failure::{Failure, Result};
use crate::output::{QUESTION, USAGE, native_question, updates_of};

/// How long the host waits before it asks again.
const PAUSE: Duration = Duration::from_secs(2);
/// On an answer: how many parts of the service it has already.
const SENT: &str = "_foundry_provider_output_count";

const NO_TOKEN: &str =
    "Cannot recover a provider background job without its stored continuation token.";
const NOT_SENT: &str =
    "Provider background submission stopped before its token was saved; cannot safely retry it.";

/// How the work at the service ended for this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Provided {
    Whole,
    /// The caller does not want the answer any more.
    Cancelled,
    /// The server ends, and a later start goes on.
    Paused,
}

impl Turn<'_> {
    /// `Some`: the work must end here.
    fn end_now(&self, is_saved: bool) -> Result<Option<Provided>> {
        let exchange = self.exchange;
        if exchange.is_cancelled() {
            if !is_saved {
                tracing::warn!(
                    "Provider background submission was cancelled before a token was saved; remote work may continue."
                );
            }
            return Ok(Some(Provided::Cancelled));
        }
        if !exchange.closing.is_stopped() {
            return Ok(None);
        }
        if !is_saved {
            return Err(Failure::public(NOT_SENT));
        }
        if self.host.recovers {
            return Ok(Some(Provided::Paused));
        }
        Err(Failure::broken(
            "Provider background recovery requires background_recovery=True.",
        ))
    }

    /// Runs the agent one time and gives its whole answer. `None`: somebody stopped it.
    async fn ask(
        &self,
        agent: &dyn Agent,
        session: &Session,
        messages: Vec<Message>,
        options: ChatOptions,
    ) -> Result<Option<AgentResponse>> {
        let request = RunRequest {
            options,
            delivery: Delivery::Whole,
            ..self.request(session, messages)
        };
        let run = async {
            let answer = agent.respond(request).finish().await?;
            decisions::record(session, &self.exchange.id, false)?;
            Ok::<_, Failure>(answer)
        };
        match self.exchange.unless_stopped(run).await {
            // The run can see the stop before the host does.
            Some(Err(failure)) if failure.is_stop() && self.exchange.is_stopped() => Ok(None),
            ran => ran.transpose(),
        }
    }

    /// Sends the parts that the caller does not have yet.
    async fn send(
        &self,
        state: &ProviderState,
        sent: &mut usize,
        publisher: &mut Publisher<'_>,
    ) -> Result<Option<Provided>> {
        while let Some(part) = state.outputs.get(*sent) {
            if let Some(end) = self.end_now(true)? {
                return Ok(Some(end));
            }
            let part: AgentResponse = serde_json::from_value(part.clone())
                .map_err(|_| Failure::broken("The stored provider output is invalid."))?;
            write(part, publisher).await?;
            *sent += 1;
            let notes = &mut publisher.output.answer.notes;
            notes.insert(SENT.to_owned(), json!(*sent));
        }
        Ok(None)
    }

    /// The work of an answer that an earlier start of this sandbox began.
    fn restored(&self, session: &Session) -> Result<ProviderState> {
        let saved = value(session, PROVIDER)?.ok_or_else(|| Failure::public(NO_TOKEN))?;
        let of_answer = saved.get("outer_response_id").and_then(Value::as_str);
        if of_answer != Some(&*self.exchange.id) {
            return Err(Failure::public(NO_TOKEN));
        }
        let token = saved.get("continuation_token").and_then(Value::as_object);
        let token = token
            .ok_or_else(|| Failure::broken("The stored provider continuation token is invalid."))?;
        let outputs = match saved.get("outputs") {
            None => Vec::new(),
            Some(Value::Array(outputs)) if outputs.iter().all(Value::is_object) => outputs.clone(),
            Some(_) => return Err(Failure::broken("The stored provider output is invalid.")),
        };
        Ok(ProviderState {
            answer: self.exchange.id.to_string(),
            token: token.clone(),
            outputs,
            is_complete: ProviderState::has_ended(&saved),
        })
    }

    async fn keep(&self, session: &Session, state: &ProviderState) -> Result<()> {
        state.save(session);
        self.sessions.save(&self.exchange.id, session).await
    }

    /// Starts the work, or goes on with it, and waits for its end.
    pub(super) async fn provider_run(
        &self,
        agent: &dyn Agent,
        messages: Vec<Message>,
        publisher: &mut Publisher<'_>,
    ) -> Result<Provided> {
        let session = publisher.session;
        let mut sent = 0;
        let mut state = if self.exchange.is_recovery {
            let state = self.restored(session)?;
            sent = sent_until_now(&publisher.output.answer.notes)?;
            if sent > state.outputs.len() {
                return Err(Failure::broken(
                    "The persisted provider output cursor exceeds its private snapshot.",
                ));
            }
            state
        } else {
            if let Some(end) = self.end_now(false)? {
                return Ok(end);
            }
            let mut options = self.options();
            set_background(&mut options);
            let Some(first) = self.ask(agent, session, messages, options).await? else {
                let end = self.end_now(false)?;
                return Ok(end.unwrap_or(Provided::Cancelled));
            };
            let Some(token) = &first.continuation_token else {
                write(first, publisher).await?;
                return Ok(Provided::Whole);
            };
            let mut state = ProviderState {
                answer: self.exchange.id.to_string(),
                token: token.0.clone(),
                ..ProviderState::default()
            };
            state.outputs.extend(part_of(&first)?);
            self.keep(session, &state).await?;
            state
        };
        loop {
            if let Some(end) = self.send(&state, &mut sent, publisher).await? {
                return Ok(end);
            }
            if state.is_complete && !state.outputs.is_empty() {
                return Ok(Provided::Whole);
            }
            let sleep = tokio::time::sleep(PAUSE);
            let slept = self.exchange.unless_stopped(sleep).await;
            if let Some(end) = self.end_now(true)? {
                return Ok(end);
            }
            if slept.is_none() {
                continue;
            }
            let mut options = self.options();
            set_background(&mut options);
            options.store = Some(true);
            options.continuation_token = Some(ContinuationToken(state.token.clone()));
            let Some(now) = self.ask(agent, session, Vec::new(), options).await? else {
                let end = self.end_now(true)?;
                return Ok(end.unwrap_or(Provided::Cancelled));
            };
            match &now.continuation_token {
                Some(token) if token.0 == state.token => continue,
                Some(token) => {
                    state.outputs.extend(part_of(&now)?);
                    state.token.clone_from(&token.0);
                }
                None => {
                    state.outputs.push(to_json(&now, &now.messages)?);
                    state.is_complete = true;
                }
            }
            self.keep(session, &state).await?;
        }
    }
}

fn set_background(options: &mut ChatOptions) {
    let name = "background".to_owned();
    options.extra.insert(name, Value::Bool(true));
}

fn sent_until_now(notes: &JsonMap) -> Result<usize> {
    let Some(count) = notes.get(SENT) else {
        return Ok(0);
    };
    let count = count.as_u64().and_then(|count| usize::try_from(count).ok());
    count.ok_or_else(|| Failure::broken("The persisted provider output cursor is invalid."))
}

/// Writes one whole answer of the agent.
async fn write(part: AgentResponse, publisher: &mut Publisher<'_>) -> Result<()> {
    publisher.publish(updates_of(part), true, false).await?;
    publisher.output.close(true);
    let total = publisher.output.counts().total();
    let notes = &mut publisher.output.answer.notes;
    if let Some(total) = total {
        let total = serde_json::to_value(total);
        let total = total.map_err(|error| Failure::internal(error.into()))?;
        notes.insert(USAGE.to_owned(), total);
    }
    publisher.flush().await;
    Ok(())
}

/// The part of an answer that is not complete. Only what stands before the last result of a tool cannot change any more.
fn part_of(answer: &AgentResponse) -> Result<Option<Value>> {
    let has_contents = answer.messages.iter().any(|it| !it.contents.is_empty());
    let has_counts = answer.usage_details.as_ref();
    if !has_contents && has_counts.is_none_or(|counts| !crate::output::usage::has_counts(counts)) {
        return Ok(None);
    }
    let last_result = |message: &Message| {
        let mut contents = message.contents.iter();
        contents.rposition(|content| content.as_function_result().is_some())
    };
    let found = answer.messages.iter().enumerate().rev();
    let mut found = found.filter_map(|(index, message)| Some((index, last_result(message)?)));
    let Some((index, last)) = found.next() else {
        return Ok(None);
    };
    let mut messages: Vec<Message> = answer.messages.iter().take(index + 1).cloned().collect();
    if let Some(message) = messages.last_mut() {
        message.contents.truncate(last + 1);
    }
    to_json(answer, &messages).map(Some)
}

/// The saved form has no raw value, so what the host needs from it goes into the properties.
fn to_json(answer: &AgentResponse, messages: &[Message]) -> Result<Value> {
    let mut messages = messages.to_vec();
    for content in messages.iter_mut().flat_map(|it| &mut it.contents) {
        if matches!(content.kind, ContentKind::McpCall(_))
            && let Some(id) = native_question(content).map(str::to_owned)
        {
            let properties = &mut content.additional_properties;
            properties.insert(QUESTION.to_owned(), Value::from(id));
        }
    }
    let part = AgentResponse {
        messages,
        usage_details: answer.usage_details.clone(),
        finish_reason: answer.finish_reason.clone(),
        ..AgentResponse::default()
    };
    serde_json::to_value(part).map_err(|error| Failure::internal(error.into()))
}
