//! Writes a content as JSON.

use std::borrow::Cow;
use std::cell::Cell;
use std::fmt;

use serde::{Serialize, Serializer};
use serde_json::Value;

use super::call::HIDDEN_ERROR;
use super::{Content, ContentKind, MergeMode, ToolOutput};
use crate::{Annotation, JsonMap};

/// The fields that Python knows for all types together. It can write `null` for the ones that a content does not use.
pub(super) const FIELDS: [&str; 41] = [
    "text",
    "protected_data",
    "uri",
    "media_type",
    "message",
    "error_code",
    "error_details",
    "usage_details",
    "call_id",
    "name",
    "arguments",
    "exception",
    "result",
    "items",
    "file_id",
    "vector_store_id",
    "inputs",
    "outputs",
    "image_id",
    "commands",
    "timeout_ms",
    "max_output_length",
    "status",
    "actions",
    "screenshot",
    "pending_safety_checks",
    "acknowledged_safety_checks",
    "stdout",
    "stderr",
    "exit_code",
    "timed_out",
    "tool_name",
    "server_name",
    "output",
    "hosted",
    "function_call",
    "user_input_request",
    "approved",
    "id",
    "consent_link",
    "merge_mode",
];

/// The JSON object. The fields of the kind stand beside the shared ones.
#[derive(Serialize)]
struct Written<'a> {
    #[serde(rename = "type")]
    type_name: &'a str,
    #[serde(flatten)]
    kind: &'a ContentKind,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    user_input_request: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    merge_mode: Option<MergeMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    additional_properties: Option<Cow<'a, JsonMap>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    annotations: Option<&'a [Annotation]>,
    #[serde(flatten, serialize_with = "without_errors")]
    unknown: &'a JsonMap,
}

/// Writes fields that no type of this version uses. The text of an error must not get out through them either.
pub(super) fn without_errors<S: Serializer>(
    fields: &JsonMap,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if fields.is_empty() {
        return fields.serialize(serializer);
    }
    let mut fields = fields.clone();
    hide_errors(&mut fields);
    fields.serialize(serializer)
}

/// Shows the same fields as JSON.
pub(super) struct WithoutErrors<'a>(pub(super) &'a JsonMap);

impl fmt::Debug for WithoutErrors<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut fields = self.0.clone();
        hide_errors(&mut fields);
        fields.fmt(f)
    }
}

/// Hides the error of a content, and the errors in the fields that can hold only other contents.
fn hide_errors(fields: &mut JsonMap) {
    if let Some(error) = fields.get_mut("exception").filter(|error| !error.is_null()) {
        *error = Value::from(HIDDEN_ERROR);
    }
    for name in ["function_call", "screenshot"] {
        if let Some(Value::Object(inner)) = fields.get_mut(name) {
            hide_errors(inner);
        }
    }
    for name in ["items", "inputs", "outputs"] {
        if let Some(Value::Array(list)) = fields.get_mut(name) {
            let inner = list.iter_mut().filter_map(Value::as_object_mut);
            inner.for_each(hide_errors);
        }
    }
}

thread_local! {
    static HIDES_PROPERTIES: Cell<bool> = const { Cell::new(false) };
}

/// Runs `write`. No [`Content`] that it writes has its `additional_properties` in the JSON, at any depth of any value.
///
/// They are data of the program, and a model must not see them.
pub fn without_additional_properties<T>(write: impl FnOnce() -> T) -> T {
    /// Sets the old value again, also after a panic.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            HIDES_PROPERTIES.set(self.0);
        }
    }
    let _restore = Restore(HIDES_PROPERTIES.replace(true));
    write()
}

impl Serialize for Content {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Written {
            type_name: self.type_name(),
            kind: &self.kind,
            user_input_request: self.user_input_request,
            merge_mode: self.merge_mode,
            additional_properties: (!HIDES_PROPERTIES.get()).then(|| self.readable_properties()),
            annotations: self.annotations.as_deref(),
            unknown: &self.unknown,
        }
        .serialize(serializer)
    }
}

impl Content {
    /// The open properties, without a `server_label` that no reader accepts: one that is not a text, or one that names another
    /// server than the call. Without it only this old name is lost. With it the whole message is lost.
    fn readable_properties(&self) -> Cow<'_, JsonMap> {
        let properties = Cow::Borrowed(&self.additional_properties);
        let server_name = self
            .as_function_call()
            .and_then(|call| call.server_name.as_ref());
        let is_readable = match properties.get("server_label") {
            None | Some(Value::Null) => true,
            Some(Value::String(label)) => server_name.is_none_or(|name| name == label),
            Some(_) => false,
        };
        if is_readable {
            return properties;
        }
        tracing::warn!(
            content = self.type_name(),
            "the property `server_label` is not written: it is not a text, or it conflicts with the `server_name`"
        );
        let mut properties = properties.into_owned();
        properties.remove("server_label");
        Cow::Owned(properties)
    }

    /// The content as a JSON object. Fields without a value are left out.
    ///
    /// The error text of a tool and the values of the provider are never in it.
    #[must_use]
    pub fn to_json(&self) -> JsonMap {
        match serde_json::to_value(self) {
            Ok(Value::Object(fields)) => fields,
            // A content has only texts, numbers and JSON, so writing it cannot fail.
            _ => JsonMap::new(),
        }
    }

    /// The same as [`Content::to_json`], with `null` for each field that this content does not use.
    ///
    /// Python can write this form too. Use it for a reader that wants all fields.
    #[must_use]
    pub fn to_json_with_nulls(&self) -> JsonMap {
        let mut fields = self.to_json();
        if let Some((name, inner)) = self.inner_with_nulls() {
            fields.insert(name.to_owned(), inner);
        }
        for name in FIELDS {
            fields.entry(name).or_insert(Value::Null);
        }
        fields
    }

    /// The field that holds other contents.
    fn inner_with_nulls(&self) -> Option<(&'static str, Value)> {
        let one = |content: &Self| Value::Object(content.to_json_with_nulls());
        let all = |contents: &Vec<Self>| Value::Array(contents.iter().map(one).collect());
        Some(match &self.kind {
            ContentKind::FunctionResult(body) => ("items", all(body.items.as_ref()?)),
            ContentKind::SearchResult(body) => ("items", all(body.items.as_ref()?)),
            ContentKind::CodeInterpreterCall(body) => ("inputs", all(body.inputs.as_ref()?)),
            ContentKind::CodeInterpreterResult(body) => ("outputs", all(body.outputs.as_ref()?)),
            ContentKind::ShellResult(body) => ("outputs", all(body.outputs.as_ref()?)),
            ContentKind::ImageGenerationResult(body) => {
                ("outputs", output_with_nulls(body.outputs.as_ref()?))
            }
            ContentKind::McpResult(body) => ("output", output_with_nulls(body.output.as_ref()?)),
            ContentKind::ApprovalRequest(body) => ("function_call", one(&body.function_call)),
            ContentKind::ApprovalResponse(body) => {
                ("function_call", one(body.function_call.as_ref()?))
            }
            ContentKind::ComputerResult(body) => ("screenshot", one(body.screenshot.as_ref()?)),
            _ => return None,
        })
    }
}

fn output_with_nulls(output: &ToolOutput) -> Value {
    match output {
        ToolOutput::Content(content) => Value::Object(content.to_json_with_nulls()),
        ToolOutput::List(items) => Value::Array(items.iter().map(output_with_nulls).collect()),
        ToolOutput::Json(value) => value.clone(),
    }
}
