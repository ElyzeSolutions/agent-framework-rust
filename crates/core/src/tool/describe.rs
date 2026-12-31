//! Describes the parameters of a tool in a prompt, for a program where the model writes code that calls tools.

use std::collections::BTreeMap;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

/// How a prompt shows the parameters of a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParameterFormat {
    /// `{name: {type, required, description, enum, default}}`, when that says everything.
    Compact,
    /// The whole JSON schema.
    Json,
}

impl ParameterFormat {
    /// The name in settings.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Json => "json",
        }
    }
}

impl std::str::FromStr for ParameterFormat {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        match name {
            "compact" => Ok(Self::Compact),
            "json" => Ok(Self::Json),
            _ => {
                let text = "parameter_format must be 'compact' or 'json'.";
                Err(Error::new(ErrorKind::InvalidValue, text))
            }
        }
    }
}

/// One format for all tools, or one for each name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DescriptionFormat {
    /// The same for all tools.
    All(ParameterFormat),
    /// By the name of the tool.
    ByTool(BTreeMap<String, ParameterFormat>),
}

impl TryFrom<&Value> for DescriptionFormat {
    type Error = Error;

    /// Reads the setting `tool_description_format`: a format, or an object with one format for each tool.
    fn try_from(value: &Value) -> Result<Self> {
        let read = |place: &str, value: &Value| {
            let Some(name) = value.as_str() else {
                let text = format!("{place} must be a string ('compact' or 'json').");
                return Err(Error::new(ErrorKind::InvalidType, text));
            };
            name.parse().map_err(|_| {
                let text = format!("{place} must be 'compact' or 'json'; got '{name}'.");
                Error::new(ErrorKind::InvalidValue, text)
            })
        };
        let Value::Object(tools) = value else {
            return read("tool_description_format", value).map(Self::All);
        };
        let read = |(name, value): (&String, &Value)| {
            let format = read(&format!("tool_description_format['{name}']"), value)?;
            Ok((name.clone(), format))
        };
        tools
            .iter()
            .map(read)
            .collect::<Result<_>>()
            .map(Self::ByTool)
    }
}

/// Shows the parameters in this format. The answer also says which format it has: a schema with a rule that the short form cannot show
/// stays whole.
#[must_use]
pub fn describe_parameters(schema: &Value, format: ParameterFormat) -> (ParameterFormat, Value) {
    let short = match format {
        ParameterFormat::Compact => compact(schema),
        ParameterFormat::Json => None,
    };
    match short {
        Some(short) => (ParameterFormat::Compact, Value::Object(short)),
        None => (ParameterFormat::Json, schema.clone()),
    }
}

/// The short form, when the schema has only what this form can show.
fn compact(schema: &Value) -> Option<JsonMap> {
    let schema = schema.as_object()?;
    let root = ["type", "properties", "required", "title", "description"];
    if schema.get("type")? != "object" || !has_only(schema, &root) {
        return None;
    }
    let properties = schema.get("properties")?.as_object()?;
    let required = match schema.get("required") {
        Some(names) => names.as_array()?.as_slice(),
        None => &[],
    };
    let is_known = |name: &Value| {
        name.as_str()
            .is_some_and(|name| properties.contains_key(name))
    };
    if !required.iter().all(is_known) {
        return None;
    }
    let parts = properties.iter().map(|(name, property)| {
        let property = property.as_object()?;
        let kind = property.get("type")?;
        let is_simple = ["string", "integer", "number", "boolean", "null"]
            .iter()
            .any(|name| kind == name);
        if !is_simple
            || !has_only(
                property,
                &["type", "title", "description", "enum", "default"],
            )
        {
            return None;
        }
        let is_required = required.iter().any(|known| known == name);
        let mut short = JsonMap::from_iter([
            ("type".to_owned(), kind.clone()),
            ("required".to_owned(), Value::Bool(is_required)),
        ]);
        for key in ["description", "enum", "default"] {
            if let Some(value) = property.get(key) {
                short.insert(key.to_owned(), value.clone());
            }
        }
        Some((name.clone(), Value::Object(short)))
    });
    parts.collect()
}

fn has_only(object: &JsonMap, names: &[&str]) -> bool {
    object.keys().all(|key| names.contains(&key.as_str()))
}
