//! A person approved a call with exact arguments. When middleware changes them, the person must decide again.

use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::{ApprovalRequest, Content, JsonMap};
use agent_framework_core::{ToolCall, ToolError};
use serde_json::Value;

const REASON: &str = "Function arguments changed after approval.";

/// The approved arguments of one call.
pub(super) struct Approved {
    /// `None`: nobody approved this call, so middleware may change it.
    arguments: Option<JsonMap>,
    call: Content,
    has_run: AtomicBool,
}

impl Approved {
    /// Takes a copy before middleware sees the call.
    pub(super) fn of(call: &Content, prepared: &ToolCall) -> Self {
        Self {
            arguments: prepared.is_approved().then(|| prepared.arguments.clone()),
            call: call.clone(),
            has_run: AtomicBool::new(false),
        }
    }

    /// Directly before the tool runs.
    ///
    /// # Errors
    ///
    /// The arguments are not the approved ones. The error ends the run with a new request.
    pub(super) fn check(&self, arguments: &JsonMap) -> Result<(), ToolError> {
        if let Some(request) = self.replacement(arguments) {
            return Err(ToolError::EndRun(Some(vec![request])));
        }
        self.has_run.store(true, Ordering::Release);
        Ok(())
    }

    /// After the middleware: a result that came without the tool is not for the approved arguments either.
    pub(super) fn check_end(
        &self,
        call: &ToolCall,
        end: &Result<(), ToolError>,
    ) -> Option<Content> {
        let gives_result = matches!(end, Ok(()) | Err(ToolError::EndRun(_)));
        if self.has_run.load(Ordering::Acquire) || !gives_result {
            return None;
        }
        self.replacement(&call.arguments)
    }

    fn replacement(&self, arguments: &JsonMap) -> Option<Content> {
        let approved = self.arguments.as_ref()?;
        (!is_same_map(approved, arguments)).then(|| replacement(&self.call, arguments))
    }
}

/// The request for the new arguments. Its id is new, so the old decision cannot answer it.
fn replacement(call: &Content, arguments: &JsonMap) -> Content {
    let mut call = call.clone();
    let mut id = String::new();
    if let Some(body) = call.as_function_call_mut() {
        body.arguments = Some(arguments.clone().into());
        id.clone_from(body.id.as_ref().unwrap_or(&body.call_id));
    }
    let id = format!("{id}:replacement:{}", uuid::Uuid::new_v4().simple());
    let request = ApprovalRequest {
        id: id.clone(),
        function_call: Box::new(call),
    };
    let mut request = Content::from(request);
    request.additional_properties = JsonMap::from_iter([
        ("_approval_request_id".to_owned(), Value::from(id)),
        (
            "_replacement_approval_request".to_owned(),
            Value::Bool(true),
        ),
        ("reason".to_owned(), Value::from(REASON)),
    ]);
    request
}

/// True for a request that this module made.
pub(super) fn is_replacement(content: &Content) -> bool {
    let mark = content
        .additional_properties
        .get("_replacement_approval_request");
    content.as_approval_request().is_some() && mark == Some(&Value::Bool(true))
}

fn is_same_map(one: &JsonMap, other: &JsonMap) -> bool {
    let has_same =
        |(key, value): (&String, &Value)| other.get(key).is_some_and(|other| is_same(value, other));
    one.len() == other.len() && one.iter().all(has_same)
}

/// Compares exactly: `1` is not `1.0`, and `0.0` is not `-0.0`. The order of the keys has no meaning.
fn is_same(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Object(one), Value::Object(other)) => is_same_map(one, other),
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len()
                && one
                    .iter()
                    .zip(other)
                    .all(|(one, other)| is_same(one, other))
        }
        (Value::Number(one), Value::Number(other)) if one.is_f64() && other.is_f64() => {
            one.as_f64().map(f64::to_bits) == other.as_f64().map(f64::to_bits)
        }
        _ => one == other,
    }
}
