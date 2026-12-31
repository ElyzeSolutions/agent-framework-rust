//! Which tools the model may use.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

/// Whether the model calls tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToolMode {
    /// The model decides.
    #[default]
    Auto,
    /// At least one tool. It counts for the first request of a run: later requests are free, so the model can answer.
    Required,
    /// No tool. The model must answer.
    None,
}

impl ToolMode {
    fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Required => "required",
            Self::None => "none",
        }
    }

    fn from_name(name: &str) -> Result<Self> {
        match name {
            "auto" => Ok(Self::Auto),
            "required" => Ok(Self::Required),
            "none" => Ok(Self::None),
            other => Err(wrong(format!("Invalid tool choice: {other}"))),
        }
    }
}

/// Whether the model must call a tool, and which one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolChoice {
    /// Whether the model calls tools.
    pub mode: ToolMode,
    /// The model must call this tool. Only with [`ToolMode::Required`].
    pub function: Option<String>,
    /// The model may use only these tools. The request still has all of them, so the prompt cache stays valid. Not with
    /// [`ToolMode::None`].
    pub allowed: Option<Vec<String>>,
}

impl ToolChoice {
    /// The model decides.
    pub const AUTO: Self = Self::of(ToolMode::Auto);
    /// At least one tool.
    pub const REQUIRED: Self = Self::of(ToolMode::Required);
    /// No tool.
    pub const NONE: Self = Self::of(ToolMode::None);

    const fn of(mode: ToolMode) -> Self {
        Self {
            mode,
            function: None,
            allowed: None,
        }
    }

    /// The model must call the tool with this name.
    pub fn function(name: impl Into<String>) -> Self {
        Self {
            function: Some(name.into()),
            ..Self::REQUIRED
        }
    }

    /// The model may use only the tools with these names.
    #[must_use]
    pub fn only<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        self.allowed = Some(names.into_iter().map(Into::into).collect());
        self
    }

    /// Reads the JSON form: `"auto"`, `"required"`, `"none"`, or a map with `mode` and the other fields. `null` is no choice.
    ///
    /// # Errors
    ///
    /// The mode has another name, or a field does not fit the mode.
    pub fn from_json(value: &Value) -> Result<Option<Self>> {
        let map = match value {
            Value::Null => return Ok(None),
            Value::String(name) => {
                return ToolMode::from_name(name).map(|mode| Some(Self::of(mode)));
            }
            Value::Object(map) => map,
            other => return Err(wrong(format!("Invalid tool choice: {other}"))),
        };
        let mode = match map.get("mode") {
            Some(Value::String(name)) => ToolMode::from_name(name)?,
            Some(other) => return Err(wrong(format!("Invalid tool choice: {other}"))),
            None => return Err(wrong("tool_choice dict must contain 'mode' key")),
        };
        let choice = Self {
            mode,
            function: read_function(map, mode)?,
            allowed: read_allowed(map)?,
        };
        choice.validate()?;
        Ok(Some(choice))
    }

    /// The JSON form, always as a map.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut map = JsonMap::new();
        map.insert("mode".to_owned(), self.mode.name().into());
        if let Some(function) = &self.function {
            map.insert(
                "required_function_name".to_owned(),
                function.as_str().into(),
            );
        }
        if let Some(allowed) = &self.allowed {
            map.insert("allowed_tools".to_owned(), allowed.clone().into());
        }
        Value::Object(map)
    }

    /// Checks that the fields fit the mode.
    ///
    /// # Errors
    ///
    /// A field does not fit the mode.
    pub fn validate(&self) -> Result<()> {
        if self.mode != ToolMode::Required && self.function.is_some() {
            return Err(wrong(
                "tool_choice with mode other than 'required' cannot have 'required_function_name'",
            ));
        }
        if self.mode == ToolMode::None && self.allowed.is_some() {
            return Err(wrong(
                "tool_choice 'allowed_tools' is only valid when mode is 'auto' or 'required'",
            ));
        }
        Ok(())
    }
}

fn read_function(map: &JsonMap, mode: ToolMode) -> Result<Option<String>> {
    match map.get("required_function_name") {
        None => Ok(None),
        Some(Value::String(name)) => Ok(Some(name.clone())),
        // Saved data can say in this way that any tool is right.
        Some(Value::Null) if mode == ToolMode::Required => Ok(None),
        Some(_) => Err(wrong(
            "tool_choice 'required_function_name' must be a string",
        )),
    }
}

fn read_allowed(map: &JsonMap) -> Result<Option<Vec<String>>> {
    let Some(value) = map.get("allowed_tools") else {
        return Ok(None);
    };
    let Value::Array(names) = value else {
        return Err(wrong(
            "tool_choice 'allowed_tools' must be a non-string sequence of strings",
        ));
    };
    let names = names.iter().map(|name| name.as_str().map(str::to_owned));
    let names: Option<Vec<_>> = names.collect();
    names
        .map(Some)
        .ok_or_else(|| wrong("tool_choice 'allowed_tools' must contain only strings"))
}

fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::Content, text)
}
