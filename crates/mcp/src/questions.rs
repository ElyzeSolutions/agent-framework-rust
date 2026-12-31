//! A server can ask questions in place of a result. The answers go back with the same request.

use std::time::Duration;

use agent_framework_core::types::JsonMap;
use futures_util::future::try_join_all;
use serde_json::{Value, json};

use crate::McpError;
use crate::link::{Answers, McpHost, McpLink, McpRequest, in_time};

/// The most times that a server gets answers before it gives a result, as in Python.
const MAX_ROUNDS: u32 = 10;

/// Sends a request and answers the questions of the server until it gives a result.
///
/// Each request has the time limit `limit`. The time for the answers does not count: a model or a person can take long.
pub(crate) async fn request(
    link: &dyn McpLink,
    host: &dyn McpHost,
    mut request: McpRequest,
    limit: Option<Duration>,
) -> Result<JsonMap, McpError> {
    let mut empty_rounds = 0;
    for round in 0..=MAX_ROUNDS {
        let result = in_time(limit, link.request(request.clone())).await;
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
        let responses = answer(host, questions).await?;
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

/// Answers questions at the same time, by their keys.
pub(crate) async fn answer(host: &dyn McpHost, questions: JsonMap) -> Result<JsonMap, McpError> {
    let answers = questions.into_iter().map(async |(key, question)| {
        let answer = match question.get("method").and_then(Value::as_str) {
            Some("sampling/createMessage") => {
                let params = match question.get("params") {
                    Some(Value::Object(params)) => params.clone(),
                    _ => JsonMap::new(),
                };
                Value::Object(host.sample_for_call(params).await?)
            }
            // Nobody can fill a form of the server here, and the program gives it no folders.
            Some("elicitation/create") => json!({ "action": "decline" }),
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
