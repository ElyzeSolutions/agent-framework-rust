//! The list of tools that the model reads.

use std::fmt::Write as _;

use agent_framework_core::types::{Letters, spaced_json};
use agent_framework_core::{DescriptionFormat, ParameterFormat, Tool, describe_parameters};
use serde_json::Value;

/// The small differences between the lists of two providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListStyle {
    /// The line when there is no tool.
    pub empty: &'static str,
    /// What is before the fences of a schema.
    pub fence_indent: &'static str,
}

/// One block of lines for each tool: its name, its description and its parameters.
#[must_use]
pub fn tool_lines(tools: &[Tool], format: &DescriptionFormat, style: ListStyle) -> String {
    if tools.is_empty() {
        return style.empty.to_owned();
    }
    let mut lines = Vec::new();
    for tool in tools {
        let spec = tool.spec();
        let wanted = match format {
            DescriptionFormat::All(format) => *format,
            DescriptionFormat::ByTool(formats) => {
                let format = formats.get(tool.name()).copied();
                format.unwrap_or(ParameterFormat::Compact)
            }
            _ => ParameterFormat::Compact,
        };
        let description = match spec.description.trim() {
            "" => "No description provided.",
            description => description,
        };
        lines.push(format!("- `{}`: {description}", tool.name()));
        let (used, parameters) = describe_parameters(&spec.parameters, wanted);
        match (used, parameters.as_object()) {
            (ParameterFormat::Compact, Some(parameters)) if parameters.is_empty() => {
                lines.push("  Parameters: none.".to_owned());
            }
            (ParameterFormat::Compact, Some(parameters)) => {
                let parameters = parameters.iter();
                lines.extend(parameters.map(|(name, parameter)| line(name, parameter)));
            }
            _ => {
                if wanted == ParameterFormat::Compact {
                    lines.push(
                        "  Using JSON Schema because the parameter schema cannot be represented faithfully in compact form."
                            .to_owned(),
                    );
                }
                let indent = style.fence_indent;
                lines.push("  Parameters (JSON Schema):".to_owned());
                lines.push(format!("{indent}```json"));
                lines.push(format!("{parameters:#}"));
                lines.push(format!("{indent}```"));
            }
        }
    }
    lines.join("\n")
}

fn line(name: &str, parameter: &Value) -> String {
    let text = |key: &str| parameter.get(key).and_then(Value::as_str);
    let need = if parameter.get("required") == Some(&Value::Bool(true)) {
        "required"
    } else {
        "optional"
    };
    let mut line = format!("  - `{name}` ({}, {need})", text("type").unwrap_or("any"));
    if let Some(description) = text("description").filter(|text| !text.is_empty()) {
        let _ = write!(line, ": {description}");
    }
    for (key, label) in [("enum", "Allowed values"), ("default", "Default")] {
        if let Some(value) = parameter.get(key) {
            let _ = write!(
                line,
                " {label}: {}.",
                spaced_json(value, Letters::Ascii, false)
            );
        }
    }
    line
}
