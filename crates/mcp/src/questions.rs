//! A server can ask questions in place of a result. The answers go back with the same request.

use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Progress, Values};
use futures_util::future::try_join_all;
use serde_json::{Value, json};

use crate::link::{Answers, McpHost as _, McpLink, McpRequest};
use crate::server::Host;
use crate::{CallProgress, McpError};

/// The most times that a server gets answers before it gives a result, as in Python.
const MAX_ROUNDS: u32 = 10;

/// What a request gets from its run.
#[derive(Clone, Copy)]
pub(crate) struct Run<'a> {
    /// They say whose question it is.
    pub(crate) values: &'a Values,
    /// Hears how far a call of a tool is.
    pub(crate) progress: Option<&'a Progress>,
}

impl<'a> Run<'a> {
    /// A run that nobody listens to.
    pub(crate) const fn new(values: &'a Values) -> Self {
        Self {
            values,
            progress: None,
        }
    }
}

/// Who sends a request.
#[derive(Clone, Copy)]
pub(crate) struct Asker<'a> {
    pub(crate) host: &'a Host,
    pub(crate) run: Run<'a>,
    /// The time limit of one request.
    pub(crate) limit: Option<Duration>,
}

/// Sends a request and answers the questions of the server until it gives a result.
///
/// Each request has the time limit of `asker`. The time for the answers does not count: a model or a person can take long.
pub(crate) async fn request(
    link: &dyn McpLink,
    asker: Asker<'_>,
    mut request: McpRequest,
) -> Result<JsonMap, McpError> {
    let mut empty_rounds = 0;
    for round in 0..=MAX_ROUNDS {
        // A new one for each request, because the server starts again with small numbers.
        let listener = asker.run.progress.map(Listener::new);
        let answer = match &listener {
            Some(listener) if matches!(request, McpRequest::CallTool(_)) => {
                link.request_with_progress(request.clone(), listener.0.clone())
            }
            _ => link.request(request.clone()),
        };
        let result = asker.host.pauses.in_time(asker.limit, answer).await;
        drop(listener);
        let mut result = result.map_err(|cause| match round {
            0 => cause,
            _ => cause.after_start(),
        })?;
        if result.get("resultType").and_then(Value::as_str) != Some("input_required") {
            return Ok(result);
        }
        if round == MAX_ROUNDS {
            break;
        }
        let questions = match result.remove("inputRequests") {
            Some(Value::Object(questions)) => questions,
            _ => JsonMap::new(),
        };
        let state = match result.remove("requestState") {
            Some(Value::String(state)) => Some(state),
            _ => None,
        };
        if questions.is_empty() {
            if state.is_none() {
                let text = "The server asks for input and has no question.";
                return Err(McpError::Other(text.into()));
            }
            // The server only wants more time.
            tokio::time::sleep(Duration::from_millis(50 << empty_rounds.min(2))).await;
            empty_rounds += 1;
        } else {
            empty_rounds = 0;
        }
        let responses = asker.answer(questions).await?;
        set_answers(&mut request, Answers { responses, state });
    }
    Err(McpError::Other(format!(
        "The server did not give a result after {MAX_ROUNDS} rounds of questions."
    )))
}

fn set_answers(request: &mut McpRequest, new: Answers) {
    match request {
        McpRequest::CallTool(request) | McpRequest::GetPrompt(request) => {
            request.answers = Some(new);
        }
        McpRequest::ReadResource { answers, .. } => *answers = Some(new),
        _ => {}
    }
}

/// The listener of one request. It hears nothing after the end of the request.
struct Listener(CallProgress);

impl Listener {
    fn new(reader: &Progress) -> Self {
        Self(CallProgress::new(reader.clone()))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.end();
    }
}

impl Asker<'_> {
    /// Answers questions at the same time, by their keys.
    pub(crate) async fn answer(self, questions: JsonMap) -> Result<JsonMap, McpError> {
        let answers = questions.into_iter().map(async |(key, mut question)| {
            let params = match question.get_mut("params").map(Value::take) {
                Some(Value::Object(params)) => params,
                _ => JsonMap::new(),
            };
            let answer = match question.get("method").and_then(Value::as_str) {
                Some("sampling/createMessage") => {
                    Value::Object(self.host.sample_for_call(params).await?)
                }
                Some("elicitation/create") => {
                    Value::Object(self.host.elicit_for_call(params, self.run.values).await?)
                }
                // The program gives a server no folders.
                Some("roots/list") => json!({ "roots": [] }),
                _ => {
                    let text = "The server asks a question of an unknown kind.";
                    return Err(McpError::Other(text.into()));
                }
            };
            Ok((key, answer))
        });
        let answers = try_join_all(answers).await?;
        Ok(answers.into_iter().collect())
    }
}
