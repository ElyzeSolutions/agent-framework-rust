//! Finds the answers of the caller to the open requests.

use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, FunctionResult, Message, Result,
};
use serde_json::Value;

use crate::{DataType, DataValue, RequestInfo, WorkflowData as _};

/// The answers in these messages, each with the id of its request.
pub(super) fn read(
    messages: &[Message],
    requests: &[RequestInfo],
) -> Result<Vec<(String, DataValue)>> {
    let contents = messages.iter().flat_map(|message| &message.contents);
    contents.map(|content| answer(content, requests)).collect()
}

fn answer(content: &Content, requests: &[RequestInfo]) -> Result<(String, DataValue)> {
    match &content.kind {
        ContentKind::ApprovalResponse(response) if response.id.is_empty() => {
            refuse("Function approval response is missing its request ID.")
        }
        ContentKind::ApprovalResponse(response) => {
            Ok((response.id.clone(), DataValue::new(content.clone())))
        }
        ContentKind::FunctionResult(result) if result.call_id.is_empty() => {
            refuse("Function result is missing its call ID.")
        }
        ContentKind::FunctionResult(result) => Ok(function_answer(content, result, requests)),
        ContentKind::ComputerResult(result) if result.call_id.is_empty() => {
            refuse("Computer result is missing its call ID.")
        }
        ContentKind::ComputerResult(result) => {
            let is_asked = |asked: &Content| {
                let call = asked.as_computer_call();
                call.is_some_and(|call| call.call_id == result.call_id)
            };
            match only(requests, is_asked) {
                Some(request) => Ok((request.request_id.clone(), DataValue::new(content.clone()))),
                None => refuse(&format!(
                    "Computer result for call '{}' must match exactly one pending request.",
                    result.call_id
                )),
            }
        }
        _ => refuse("Unexpected content type while awaiting request info responses."),
    }
}

/// The id is the one of the request, or the one of the call that an agent gave to the host.
fn function_answer(
    content: &Content,
    result: &FunctionResult,
    requests: &[RequestInfo],
) -> (String, DataValue) {
    let is_asked = |asked: &Content| {
        let call = asked.as_function_call();
        call.is_some_and(|call| call.call_id == result.call_id)
    };
    let own = requests.iter().find(|one| one.request_id == result.call_id);
    let Some(request) = own.or_else(|| only(requests, is_asked)) else {
        // The workflow refuses an id that it does not know.
        return (result.call_id.clone(), DataValue::new(content.clone()));
    };
    let asked = request.data.exact::<Content>();
    let is_call = asked.is_some_and(|asked| asked.as_function_call().is_some());
    let data = if is_call && request.response_type == Content::data_type() {
        DataValue::new(content.clone())
    } else {
        plain(result, &request.response_type)
    };
    (request.request_id.clone(), data)
}

/// The value in a result. A caller can write only text there, so JSON in a text is read when the executor waits for something else.
fn plain(result: &FunctionResult, wanted: &DataType) -> DataValue {
    let value = result.result.clone().unwrap_or(Value::Null);
    let Value::String(text) = value else {
        return DataValue::json(value);
    };
    let takes_text = String::data_type().fits(wanted) || *wanted == Content::data_type();
    match serde_json::from_str::<Value>(&text) {
        Ok(value) if !takes_text => DataValue::json(value),
        _ => DataValue::new(text),
    }
}

/// The one request with a content that fits.
fn only(requests: &[RequestInfo], fits: impl Fn(&Content) -> bool) -> Option<&RequestInfo> {
    let mut found = requests.iter().filter(|request| {
        let asked = request.data.exact::<Content>();
        asked.is_some_and(|asked| fits(&asked))
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

fn refuse<T>(text: &str) -> Result<T> {
    Err(Error::new(ErrorKind::AgentInvalidResponse, text))
}
