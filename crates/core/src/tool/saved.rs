//! The JSON forms of a tool.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde_json::{Value, json};

use super::{Tool, ToolRunner};

const TYPE: &str = "function_tool";
const ALWAYS: &str = "always_require";
const NEVER: &str = "never_require";

impl Tool {
    /// The form that most services take: `{"type": "function", "function": {"name", "description", "parameters"}}`. A tool of the
    /// service is its own JSON.
    #[must_use]
    pub fn to_function_json(&self) -> Value {
        if let ToolRunner::Service(json) = self.runner() {
            return Value::Object(json.as_ref().clone());
        }
        let spec = self.spec();
        json!({
            "type": "function",
            "function": {
                "name": spec.name,
                "description": spec.description,
                "parameters": *spec.parameters,
            },
        })
    }

    /// The form for a file or a store. The Python version reads it too. The code and the JSON of the program are not in it.
    ///
    /// A tool of the service is its own JSON.
    #[must_use]
    pub fn to_json(&self) -> JsonMap {
        if let ToolRunner::Service(json) = self.runner() {
            return json.as_ref().clone();
        }
        let spec = self.spec();
        let approval = if spec.needs_approval { ALWAYS } else { NEVER };
        let all = [
            ("type", Some(TYPE.into())),
            ("name", Some(spec.name.as_str().into())),
            ("description", Some(spec.description.as_str().into())),
            ("kind", spec.kind.as_deref().map(Value::from)),
            ("approval_mode", Some(approval.into())),
            ("max_invocations", spec.max_calls.map(Value::from)),
            ("invocation_count", Some(self.call_count().into())),
            (
                "max_invocation_exceptions",
                spec.max_failures.map(Value::from),
            ),
            (
                "invocation_exception_count",
                Some(self.failure_count().into()),
            ),
            ("input_model", Some(spec.parameters.as_ref().clone())),
        ];
        all.into_iter()
            .filter_map(|(name, value)| Some((name.to_owned(), value?)))
            .collect()
    }

    /// Reads the form of [`Tool::to_json`]. The tool is a declaration: give it its code with [`Tool::with_function`]. Its counters
    /// start at 0.
    ///
    /// # Errors
    ///
    /// The JSON is not a saved tool, or one of its values is wrong.
    pub fn from_json(json: &JsonMap) -> Result<Self> {
        let text = |name: &str| match json.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.as_str())),
            Some(_) => Err(wrong(format!(
                "The field '{name}' of a tool must be a text."
            ))),
        };
        if let Some(found) = text("type")?.filter(|found| *found != TYPE) {
            return Err(wrong(format!(
                "Type mismatch: expected '{TYPE}', got '{found}'"
            )));
        }
        let limit = |name: &str| match json.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => {
                let limit = value.as_u64().and_then(|limit| u32::try_from(limit).ok());
                let limit = limit.filter(|limit| *limit > 0);
                limit
                    .map(Some)
                    .ok_or_else(|| wrong(format!("{name} must be at least 1 or None.")))
            }
        };
        let needs_approval = match text("approval_mode")? {
            None | Some(NEVER) => false,
            Some(ALWAYS) => true,
            Some(_) => {
                return Err(wrong(format!(
                    "approval_mode must be '{ALWAYS}' or '{NEVER}'."
                )));
            }
        };
        let name = text("name")?.ok_or_else(|| wrong("A tool must have a name.".to_owned()))?;
        let schema = match json.get("input_model") {
            None | Some(Value::Null) => json!({"type": "object", "properties": {}}),
            Some(schema @ Value::Object(_)) => schema.clone(),
            // Without this error, the tool would take each argument.
            Some(_) => return Err(wrong("input_model must be a JSON schema.".to_owned())),
        };
        let kind = text("kind")?.map(str::to_owned);
        let (max_calls, max_failures) = (
            limit("max_invocations")?,
            limit("max_invocation_exceptions")?,
        );
        let tool = Self::declaration(name, text("description")?.unwrap_or_default(), schema);
        Ok(tool.change(|spec| {
            spec.needs_approval = needs_approval;
            spec.kind = kind;
            spec.max_calls = max_calls;
            spec.max_failures = max_failures;
        }))
    }
}

fn wrong(text: String) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
