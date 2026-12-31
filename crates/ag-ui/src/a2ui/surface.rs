//! Surfaces as operations: the form in which a client gets them, and in which they stay in the conversation.

use agent_framework_core::types::{ContentKind, JsonMap, Message, Role};
use serde_json::{Value, json};

use crate::json::{result_text, written};

/// The field of a tool result in which a client looks for a surface.
const OPERATIONS: &str = "a2ui_operations";
const VERSION: &str = "v0.9";
/// The catalog when nobody names one.
pub(super) const BASIC_CATALOG: &str = "https://a2ui.org/specification/v0_9/basic_catalog.json";
/// The id when the model names none.
pub(super) const DEFAULT_SURFACE: &str = "dynamic-surface";

/// A surface as the person sees it now.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Surface {
    pub(super) components: Vec<Value>,
    pub(super) data: Value,
    pub(super) catalog_id: Option<String>,
}

/// What a message says about one surface.
#[derive(Default)]
struct Change {
    components: Option<Vec<Value>>,
    data: Option<Value>,
    catalog_id: Option<String>,
    is_deleted: bool,
}

/// The texts of the tool results in a conversation, the newest first. Only these can hold a surface.
pub(super) fn results(messages: &[Message]) -> impl Iterator<Item = String> + '_ {
    let tools = messages.iter().rev().filter(|it| it.role == Role::TOOL);
    let contents = tools.flat_map(|message| message.contents.iter().rev());
    contents.filter_map(|content| match &content.kind {
        ContentKind::FunctionResult(result) => result.result.as_ref().map(result_text),
        ContentKind::Text(text) => Some(text.text.clone()),
        _ => None,
    })
}

/// Finds the last state of a surface. The results come from the newest to the oldest.
///
/// A newer result can have a part only, for example new data. Then an older one gives the rest. When the newest one deletes the
/// surface, it is gone.
pub(super) fn find(results: impl Iterator<Item = String>, id: &str) -> Option<Surface> {
    let mut found: Option<Change> = None;
    for result in results.filter(|result| result.contains(OPERATIONS)) {
        let Some(change) = change_of(&result, id) else {
            continue;
        };
        match &mut found {
            None if change.is_deleted => return None,
            None => found = Some(change),
            Some(_) if change.is_deleted => {}
            Some(found) => {
                found.components = found.components.take().or(change.components);
                found.data = found.data.take().or(change.data);
                found.catalog_id = found.catalog_id.take().or(change.catalog_id);
            }
        }
        let is_whole =
            |it: &Change| it.components.is_some() && it.data.is_some() && it.catalog_id.is_some();
        if found.as_ref().is_some_and(is_whole) {
            break;
        }
    }
    let found = found?;
    Some(Surface {
        components: found.components.unwrap_or_default(),
        data: found.data.unwrap_or_default(),
        catalog_id: found.catalog_id,
    })
}

/// The end of a surface after all operations of one result. `None`: the result says nothing about it.
fn change_of(result: &str, id: &str) -> Option<Change> {
    let result: Value = serde_json::from_str(result).ok()?;
    let mut change = None;
    for operation in result.get(OPERATIONS)?.as_array()? {
        let part = |name: &str| {
            let part = operation.get(name)?.as_object()?;
            (part.get("surfaceId")?.as_str()? == id).then_some(part)
        };
        if part("deleteSurface").is_some() {
            let is_deleted = true;
            change = Some(Change {
                is_deleted,
                ..Change::default()
            });
            continue;
        }
        if let Some(part) = part("createSurface") {
            let change = change.get_or_insert_default();
            change.is_deleted = false;
            if let Some(Value::String(catalog)) = part.get("catalogId") {
                change.catalog_id = Some(catalog.clone());
            }
        }
        if let Some(part) = part("updateComponents") {
            let change = change.get_or_insert_default();
            change.is_deleted = false;
            if let Some(Value::Array(components)) = part.get("components") {
                change.components = Some(components.clone());
            }
        }
        if let Some(part) = part("updateDataModel") {
            let change = change.get_or_insert_default();
            change.is_deleted = false;
            change.data = Some(part.get("value").cloned().unwrap_or_default());
        }
    }
    change
}

/// A surface for the client.
pub(super) struct NewSurface<'a> {
    pub(super) id: &'a str,
    pub(super) catalog_id: &'a str,
    pub(super) components: &'a [Value],
    pub(super) data: &'a JsonMap,
    /// The person sees this surface already. It must not be created a second time.
    pub(super) is_update: bool,
}

impl NewSurface<'_> {
    /// The operations as the result of a tool.
    pub(super) fn write(&self) -> String {
        let Self { id, catalog_id, .. } = self;
        let mut operations = Vec::with_capacity(3);
        if !self.is_update {
            operations.push(json!({
                "version": VERSION,
                "createSurface": {"surfaceId": id, "catalogId": catalog_id},
            }));
        }
        operations.push(json!({
            "version": VERSION,
            "updateComponents": {"surfaceId": id, "components": self.components},
        }));
        if !self.data.is_empty() {
            operations.push(json!({
                "version": VERSION,
                "updateDataModel": {"surfaceId": id, "path": "/", "value": self.data},
            }));
        }
        written(&json!({OPERATIONS: operations}))
    }
}

/// A result without a surface.
pub(super) fn write_error(message: &str) -> String {
    written(&json!({"error": message}))
}
