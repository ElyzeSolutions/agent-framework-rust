//! What the client says about its components.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

use super::catalog::Catalog;
use crate::json::{is_filled, text_of};

/// The description of the context entry in which the A2UI middleware of a client sends its components.
///
/// The text must be exactly the one of the middleware. With another text the components are only a normal entry.
pub const A2UI_SCHEMA_CONTEXT: &str = "A2UI Component Schema — available components for generating UI surfaces. Use these component names and properties when creating A2UI operations.";

/// The components and the rules of the client for its surfaces.
///
/// All of it comes from the client. The model of the agent gets it as data of a user, and never as an instruction of the server. The
/// model that designs surfaces gets it between its rules. It has one tool, so the client can only spoil its own surface. Write no secret into these rules.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct A2uiContext {
    /// The entries that are not the components.
    pub(super) entries: Vec<JsonMap>,
    /// The components, as the client sent them.
    pub(super) schema: Option<Value>,
}

impl A2uiContext {
    /// Reads the entries of the field `context` of a request.
    #[must_use]
    pub fn from_entries(entries: &[JsonMap]) -> Self {
        let mut context = Self::default();
        for entry in entries {
            if entry.get("description").and_then(Value::as_str) == Some(A2UI_SCHEMA_CONTEXT) {
                context.schema = entry.get("value").filter(|value| !value.is_null()).cloned();
            } else {
                context.entries.push(entry.clone());
            }
        }
        context
    }

    /// The entries that are not the components.
    #[must_use]
    pub fn entries(&self) -> &[JsonMap] {
        &self.entries
    }

    /// The components, as the client sent them: a JSON text or an object.
    #[must_use]
    pub const fn schema(&self) -> Option<&Value> {
        self.schema.as_ref()
    }

    /// True when the client said nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.schema.is_none()
    }

    /// The context as text for a model.
    pub(super) fn prompt(&self) -> String {
        let mut parts = Vec::new();
        for entry in &self.entries {
            let text = |name: &str| {
                let value = entry.get(name).filter(|value| !value.is_null());
                value.map_or_else(String::new, text_of)
            };
            let (description, value) = (text("description"), text("value"));
            if !description.is_empty() {
                parts.push(format!("## {description}\n{value}\n"));
            } else if !value.is_empty() {
                parts.push(format!("{value}\n"));
            }
        }
        if let Some(schema) = self.schema.as_ref().filter(|schema| is_filled(schema)) {
            parts.push(format!("## Available Components\n{}\n", text_of(schema)));
        }
        parts.join("\n")
    }

    /// The components for the check of a surface. Without usable ones, only the structure of a surface is checked.
    pub(super) fn catalog(&self) -> Option<Catalog> {
        let schema = self.schema.as_ref().filter(|schema| is_filled(schema))?;
        match schema {
            Value::Object(schema) => Catalog::read(schema),
            Value::String(text) => {
                if let Ok(Value::Object(schema)) = serde_json::from_str(text) {
                    return Catalog::read(&schema);
                }
                tracing::warn!(
                    "the A2UI components of the client are not a JSON object; surfaces are checked without them"
                );
                None
            }
            _ => {
                tracing::warn!(
                    "the A2UI components of the client have a wrong type; surfaces are checked without them"
                );
                None
            }
        }
    }

    /// The id of the catalog that the client registered.
    pub(super) fn catalog_id(&self) -> Option<String> {
        if let Some(schema) = self.schema.as_ref().filter(|schema| is_filled(schema)) {
            let schema = crate::json::read_object(schema)?;
            let id = schema.get("catalogId")?.as_str()?;
            return Some(id.to_owned()).filter(|id| !id.is_empty());
        }
        let is_catalog = |entry: &&JsonMap| {
            let text = |name: &str| entry.get(name).and_then(Value::as_str).unwrap_or_default();
            text("description").contains("A2UI catalog") && !text("value").is_empty()
        };
        let entry = self.entries.iter().find(is_catalog)?;
        let list = entry.get("value")?.as_str()?;
        list.lines().find_map(first_item)
    }
}

/// The first word of an item of a list: `- the-id and more`.
fn first_item(line: &str) -> Option<String> {
    let item = line.trim_start().strip_prefix('-')?;
    if !item.starts_with(char::is_whitespace) {
        return None;
    }
    item.split_whitespace().next().map(str::to_owned)
}

/// What the client says about surfaces for one run: yes, no, or yes with the name of its own tool for them.
///
/// It is only a wish. The server must allow it, see [`AgUiOptions::a2ui`](crate::AgUiOptions::a2ui).
pub(super) fn wish(forwarded: Option<&JsonMap>) -> Option<&Value> {
    let forwarded = forwarded?;
    let wish = forwarded
        .get("injectA2UITool")
        .or_else(|| forwarded.get("inject_a2ui_tool"));
    wish.filter(|wish| !wish.is_null())
}
