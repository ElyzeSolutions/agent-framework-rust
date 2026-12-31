//! The input of a request, for the agent and for the store.

use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::StoreResult;
use serde_json::{Value, json};

use crate::clean::clean_map;
use crate::convert::{kind_of, text};
use crate::ids;
use crate::store::{ResponseOwner, ResponseStore};

/// Fields that only a server writes. An item with a `response_id` counts as output of the host, so a caller must not write one.
const OF_SERVER: [&str; 3] = ["response_id", "agent_reference", "created_by"];

/// The input as a list of items. A text is a message of the user.
pub(super) fn expand(input: Option<&Value>) -> Vec<JsonMap> {
    match input {
        Some(Value::String(text)) => vec![message(json!("user"), text)],
        Some(Value::Array(items)) => {
            let items = items.iter().filter_map(Value::as_object);
            items.map(|item| with_type(item.clone())).collect()
        }
        _ => Vec::new(),
    }
}

fn message(role: Value, text: &str) -> JsonMap {
    let mut item = JsonMap::new();
    item.insert("type".to_owned(), json!("message"));
    item.insert("role".to_owned(), role);
    let content = json!([{"type": "input_text", "text": text}]);
    item.insert("content".to_owned(), content);
    item
}

/// An item without a type is a message, or a name of a stored item.
fn with_type(mut item: JsonMap) -> JsonMap {
    for field in OF_SERVER {
        item.remove(field);
    }
    if !item.get("type").is_some_and(Value::is_string) {
        let is_name =
            item.contains_key("id") && !item.contains_key("role") && !item.contains_key("content");
        let kind = if is_name { "item_reference" } else { "message" };
        item.insert("type".to_owned(), json!(kind));
    }
    if kind_of(&item) == "message"
        && let Some(Value::String(text)) = item.get("content")
    {
        let content = if text.is_empty() {
            json!([])
        } else {
            json!([{"type": "input_text", "text": text}])
        };
        item.insert("content".to_owned(), content);
    }
    item
}

/// Puts the stored items in the place of their names. A name that the owner does not have goes away.
pub(super) async fn resolve(
    store: &dyn ResponseStore,
    owner: &ResponseOwner,
    items: Vec<JsonMap>,
) -> StoreResult<Vec<JsonMap>> {
    let is_name = |item: &JsonMap| kind_of(item) == "item_reference";
    let names = items.iter().filter(|item| is_name(item));
    let names: Vec<String> = names
        .filter_map(|item| text(item, "id").map(str::to_owned))
        .collect();
    if names.is_empty() {
        return Ok(items.into_iter().filter(|item| !is_name(item)).collect());
    }
    let mut stored = store.items(owner, &names).await?.into_iter();
    let resolved = items.into_iter().filter_map(|item| {
        if !is_name(&item) {
            return Some(item);
        }
        text(&item, "id")?;
        let mut item = stored.next()??;
        // The notes of the host belong to the first item. A copy of a question must not open it again.
        clean_map(&mut item);
        for field in OF_SERVER {
            item.remove(field);
        }
        if kind_of(&item) == "output_message" {
            item.insert("type".to_owned(), json!("message"));
        }
        Some(item)
    });
    Ok(resolved.collect())
}

/// The items for the store, with new ids. An item of a type that the service does not know stays out.
pub(super) fn to_store(items: &[JsonMap], response_id: &str) -> Vec<JsonMap> {
    let items = items.iter().filter_map(|item| {
        let mut item = item.clone();
        let kind = kind_of(&item).to_owned();
        let prefix = ids::prefix_of(&kind)?;
        item.insert("id".to_owned(), json!(ids::new_id(prefix, response_id)));
        match kind.as_str() {
            "output_message"
            | "apply_patch_call"
            | "apply_patch_call_output"
            | "tool_search_call"
            | "tool_search_output" => {
                item.entry("status").or_insert_with(|| json!("completed"));
            }
            "message"
            | "function_call"
            | "function_call_output"
            | "computer_call"
            | "computer_call_output"
            | "file_search_call"
            | "web_search_call"
            | "image_generation_call"
            | "code_interpreter_call"
            | "local_shell_call"
            | "local_shell_call_output"
            | "shell_call"
            | "shell_call_output"
            | "mcp_call"
            | "memory_search_call"
            | "reasoning" => {
                item.insert("status".to_owned(), json!("completed"));
            }
            _ => {}
        }
        Some(item)
    });
    items.collect()
}
