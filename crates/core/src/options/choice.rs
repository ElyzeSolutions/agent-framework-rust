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
///
/// A choice never contradicts itself. The fields are private, and the constructors refuse what does not fit together.
///
/// ```
/// use agent_framework_core::ToolChoice;
///
/// let some = ToolChoice::AUTO.only(["search", "read"])?;
/// assert_eq!(some.allowed().map(<[String]>::len), Some(2));
/// // Exactly `delete`, and only `read`: no model can do both.
/// assert!(ToolChoice::function("delete").only(["read"]).is_err());
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolChoice {
    mode: ToolMode,
    /// Only with [`ToolMode::Required`]. When there is a list, the name is in it.
    function: Option<String>,
    /// Not with [`ToolMode::None`].
    allowed: Option<Vec<String>>,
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

    /// The model may use only the tools with these names, in the whole run. An empty list allows no tool.
    ///
    /// # Errors
    ///
    /// The choice is [`ToolChoice::NONE`], or it asks for a function that is not in the list.
    pub fn only<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Result<Self> {
        self.allowed = Some(names.into_iter().map(Into::into).collect());
        self.checked()
    }

    fn checked(self) -> Result<Self> {
        if self.mode != ToolMode::Required && self.function.is_some() {
            return Err(wrong(
                "tool_choice with mode other than 'required' cannot have 'required_function_name'",
            ));
        }
        let Some(allowed) = &self.allowed else {
            return Ok(self);
        };
        if self.mode == ToolMode::None {
            return Err(wrong(
                "tool_choice 'allowed_tools' is only valid when mode is 'auto' or 'required'",
            ));
        }
        if self
            .function
            .as_ref()
            .is_some_and(|name| !allowed.contains(name))
        {
            return Err(wrong(
                "tool_choice 'required_function_name' must be one of 'allowed_tools'",
            ));
        }
        Ok(self)
    }

    /// Whether the model calls tools.
    #[must_use]
    pub fn mode(&self) -> ToolMode {
        self.mode
    }

    /// The tool that the model must call. The mode is then [`ToolMode::Required`].
    #[must_use]
    pub fn function_name(&self) -> Option<&str> {
        self.function.as_deref()
    }

    /// The names of the only tools that the model may use. `None`: all tools of the request.
    #[must_use]
    pub fn allowed(&self) -> Option<&[String]> {
        self.allowed.as_deref()
    }

    /// The choice after the model did what it had to do. It is free to answer now, but the list of the tools that it may use still counts.
    #[must_use]
    pub fn after_call(self) -> Option<Self> {
        if self.mode != ToolMode::Required {
            return Some(self);
        }
        self.allowed.is_some().then_some(Self {
            allowed: self.allowed,
            ..Self::AUTO
        })
    }

    /// Reads the JSON form: `"auto"`, `"required"`, `"none"`, or a map with `mode` and the other fields. `null` is no choice.
    ///
    /// # Errors
    ///
    /// The mode has another name, or the fields do not fit together.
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
        choice.checked().map(Some)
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
