//! Reads the answers of a caller to the open questions of a workflow.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_foundry_hosting::{Disallowed, InvalidHostedRequest, UriPolicy};
use agent_framework_workflows::{DataType, DataValue, RequestInfo, WorkflowData as _};
use serde_json::{Value, json};

use super::project::exact;
use crate::convert::{computer_result, filled, input_part, kind_of};
use crate::failure::{Failure, Result};
use crate::output::text::text_of;

/// The questions that are open when the request comes.
#[derive(Debug, Default)]
pub(crate) struct OpenQuestions {
    /// The id at the workflow for each id that the caller got.
    pub(crate) ids: BTreeMap<String, String>,
    pub(crate) questions: BTreeMap<String, RequestInfo>,
}

/// The input does not fit the state.
fn refused(text: &'static str) -> Failure {
    InvalidHostedRequest::continuation(text).into()
}

/// The input has a wrong form.
fn mistake(text: &'static str) -> Failure {
    InvalidHostedRequest::turn(text).into()
}

const WRONG_PARTS: &str =
    "A typed content workflow reply must contain supported Responses content parts.";

fn wrong_parts() -> Failure {
    mistake(WRONG_PARTS)
}

/// The question for an approval, when it is one.
pub(super) fn approval_of(question: &RequestInfo) -> Option<Content> {
    let asked = exact::<Content>(&question.data)?;
    asked.as_approval_request().is_some().then_some(asked)
}

/// The id that the agent gave to its question.
pub(super) fn native_id(approval: &Content) -> Option<&str> {
    let id = approval.as_approval_request()?.id.as_str();
    (!id.is_empty()).then_some(id)
}

impl OpenQuestions {
    pub(crate) fn has_any(&self) -> bool {
        !self.questions.is_empty()
    }

    /// The question behind an id of the caller.
    fn find(&self, id: &str) -> Option<&RequestInfo> {
        self.questions.get(self.ids.get(id)?)
    }

    /// The ids of the caller for the approvals, by the ids of the agents. A call that runs after its approval names it.
    pub(crate) fn approval_ids(&self) -> BTreeMap<String, String> {
        let one = |(id, native): (&String, &String)| {
            let approval = approval_of(self.questions.get(native)?)?;
            Some((native_id(&approval)?.to_owned(), id.clone()))
        };
        self.ids.iter().filter_map(one).collect()
    }

    /// The answers in the input, by the id at the workflow. They must answer all open questions, each one time.
    pub(crate) fn read(
        &self,
        items: &[JsonMap],
        uris: &UriPolicy,
    ) -> Result<BTreeMap<String, DataValue>> {
        if self.questions.is_empty() || items.is_empty() {
            return Err(refused(
                "Workflow replies require an exact pending stored checkpoint.",
            ));
        }
        let mut replies = BTreeMap::new();
        for item in items {
            let (question, reply) = match kind_of(item) {
                "mcp_approval_response" => self.decision(item)?,
                "function_call_output" | "computer_call_output" => self.result(item, uris)?,
                _ => {
                    return Err(refused(
                        "Pending workflow replies cannot be mixed with new input.",
                    ));
                }
            };
            uris.check_reply(&question.response_type, &reply)?;
            if replies.insert(question.request_id.clone(), reply).is_some() {
                return Err(refused("Duplicate workflow replies are not allowed."));
            }
        }
        let answered: BTreeSet<&String> = replies.keys().collect();
        if !self.questions.keys().eq(answered) {
            return Err(refused(
                "Answer exactly the complete pending workflow request batch.",
            ));
        }
        Ok(replies)
    }

    fn decision(&self, item: &JsonMap) -> Result<(&RequestInfo, DataValue)> {
        let id = item.get("approval_request_id").and_then(Value::as_str);
        let decision = item.get("approve").and_then(Value::as_bool);
        let (Some(id), Some(is_yes)) = (id, decision) else {
            return Err(mistake(
                "An approval reply requires its exact ID and a boolean decision.",
            ));
        };
        let question = self.find(id);
        let found = question.and_then(|question| Some((question, approval_of(question)?)));
        let (question, approval) = found.ok_or_else(|| {
            refused("The approval is unavailable in this exact pending checkpoint.")
        })?;
        let answer = approval.to_approval_response(is_yes)?;
        Ok((question, DataValue::new(answer)))
    }

    fn result(&self, item: &JsonMap, uris: &UriPolicy) -> Result<(&RequestInfo, DataValue)> {
        let id = filled(item, "call_id")
            .ok_or_else(|| mistake("A workflow reply requires its pending call ID."))?;
        let question = self.find(id).ok_or_else(|| {
            refused("A reply must match its wire ID in the exact pending workflow checkpoint.")
        })?;
        let asked = exact::<Content>(&question.data);
        if asked
            .as_ref()
            .is_some_and(|asked| asked.as_approval_request().is_some())
        {
            return Err(refused(
                "An approval cannot be replaced by a function result.",
            ));
        }
        let reply = if kind_of(item) == "computer_call_output" {
            screen(item, asked.as_ref())?
        } else {
            let output = item.get("output").cloned().unwrap_or_default();
            let wants_content = question.response_type == Content::data_type();
            let call = asked.as_ref().and_then(Content::as_function_call);
            match call.filter(|_| wants_content) {
                Some(call) if call.call_id.is_empty() => {
                    return Err(refused(
                        "The pending function call has no valid correlation ID.",
                    ));
                }
                Some(call) => {
                    let result =
                        Content::function_result(call.call_id.as_str(), text_of(Some(&output)));
                    DataValue::new(result)
                }
                None => typed(output, &question.response_type, uris)?,
            }
        };
        Ok((question, reply))
    }
}

/// The screen after a call for a computer.
fn screen(item: &JsonMap, asked: Option<&Content>) -> Result<DataValue> {
    let mut result = computer_result(item).map_err(|_| {
        mistake("A computer reply requires a typed screenshot and safety acknowledgement.")
    })?;
    let call = asked
        .and_then(Content::as_computer_call)
        .ok_or_else(|| refused("The computer reply has no matching pending computer request."))?;
    if let Some(result) = result.as_computer_result_mut() {
        result.call_id.clone_from(&call.call_id);
    }
    Ok(DataValue::new(result))
}

/// Reads an output as the type that the workflow asked for.
fn typed(output: Value, wanted: &DataType, uris: &UriPolicy) -> Result<DataValue> {
    let is_one = *wanted == Content::data_type();
    let is_list = *wanted == Vec::<Content>::data_type();
    Ok(match output {
        Value::Array(parts) if is_one || is_list => {
            let mut contents = contents(&parts, uris)?;
            if is_list {
                return Ok(DataValue::new(contents));
            }
            match (contents.pop(), contents.is_empty()) {
                (Some(content), true) => DataValue::new(content),
                _ => {
                    return Err(mistake(
                        "A Content workflow reply requires exactly one content part.",
                    ));
                }
            }
        }
        Value::String(text) if is_one => DataValue::new(Content::text(text)),
        Value::String(text) if *wanted == String::data_type() => DataValue::new(text),
        Value::String(text) => {
            let value: Value = serde_json::from_str(&text)
                .map_err(|_| mistake("A typed workflow reply must contain valid JSON."))?;
            DataValue::json(value)
        }
        other => DataValue::json(other),
    })
}

fn contents(parts: &[Value], uris: &UriPolicy) -> Result<Vec<Content>> {
    if !parts.iter().all(is_part) {
        return Err(wrong_parts());
    }
    // The rule for addresses reads the parts of a message.
    let message = json!({"type": "message", "content": parts});
    let checked = uris.check_items(vec![message], Disallowed::Refuse);
    let (mut checked, _) = checked.map_err(|_| {
        InvalidHostedRequest::new(
            "A typed content workflow reply contains an invalid or disallowed attachment URI.",
        )
    })?;
    let parts = checked.pop();
    let parts = parts.as_ref().and_then(|message| message.get("content"));
    let parts = parts.and_then(Value::as_array).into_iter().flatten();
    parts
        .filter_map(Value::as_object)
        .map(|part| input_part(part).map_err(|_| wrong_parts()))
        .collect()
}

/// True when a part has all fields that its type needs, each with a text.
pub(crate) fn is_part(part: &Value) -> bool {
    let is_text = |name: &str| part.get(name).is_some_and(Value::is_string);
    let is_free = |name: &str| part.get(name).is_none_or(Value::is_null) || is_text(name);
    let (names, more): (&[&str], &str) = match part.get("type").and_then(Value::as_str) {
        Some("input_text" | "output_text" | "text" | "summary_text" | "reasoning_text") => {
            return is_text("text");
        }
        Some("refusal") => return is_text("refusal"),
        Some("input_image" | "computer_screenshot") => (&["image_url", "file_id"], "detail"),
        Some("input_file") => (&["file_url", "file_id", "file_data"], "filename"),
        _ => return false,
    };
    let given = names.iter().filter_map(|name| part.get(*name));
    let mut given = given.filter(|value| !value.is_null()).peekable();
    let is_filled = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    given.peek().is_some() && given.all(is_filled) && is_free(more)
}
