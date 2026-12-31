//! Searches that the provider did itself.
//!
//! An item for a search has the question and the result. The agent tells them one after the other, so a question waits for its result.

use std::collections::BTreeSet;

use agent_framework_core::types::{Arguments, Content, JsonMap, SearchCall, SearchResult};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{Output, fields, own};
use crate::failure::{Failure, Result};
use crate::ids;

const PENDING: &str = "_foundry_pending_search_calls";
const FILE: &str = "file_search";
const WEB: &str = "web_search";

pub(super) fn is_known(tool: &str) -> bool {
    matches!(tool, FILE | WEB)
}

/// A question without its result. The store has this form.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pending {
    call_id: String,
    tool_name: String,
    #[serde(rename = "producer")]
    source: Option<String>,
    arguments: JsonMap,
    status: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct Searches {
    pending: Vec<Pending>,
    ids: BTreeSet<String>,
}

impl Searches {
    pub(super) fn restored(notes: &JsonMap) -> Result<Self> {
        let mut searches = Self::default();
        let Some(saved) = notes.get(PENDING) else {
            return Ok(searches);
        };
        let wrong = || Failure::broken("The persisted search calls are invalid.");
        let saved: Vec<Pending> = serde_json::from_value(saved.clone()).map_err(|_| wrong())?;
        for call in saved {
            let is_double = searches.place(call.source.as_deref(), &call.tool_name, &call.call_id);
            if !is_known(&call.tool_name) || is_double.is_some() {
                return Err(wrong());
            }
            searches.pending.push(call);
        }
        Ok(searches)
    }

    pub(super) const fn has_any(&self) -> bool {
        !self.pending.is_empty()
    }

    fn place(&self, source: Option<&str>, tool: &str, call_id: &str) -> Option<usize> {
        let is_same = |call: &Pending| {
            call.source.as_deref() == source && call.tool_name == tool && call.call_id == call_id
        };
        self.pending.iter().position(is_same)
    }

    fn save(&self, notes: &mut JsonMap) {
        if self.pending.is_empty() {
            notes.remove(PENDING);
        } else {
            notes.insert(PENDING.to_owned(), json!(self.pending));
        }
    }
}

fn arguments(arguments: Option<&Arguments>) -> JsonMap {
    match arguments {
        None => JsonMap::new(),
        Some(Arguments::Map(map)) => map.clone(),
        Some(Arguments::Text(text)) => serde_json::from_str(text).unwrap_or_default(),
    }
}

fn payload(result: Option<&Value>) -> JsonMap {
    match result {
        Some(Value::Object(map)) => map.clone(),
        Some(Value::String(text)) => serde_json::from_str(text).unwrap_or_default(),
        _ => JsonMap::new(),
    }
}

fn queries(source: Option<&Value>) -> Option<Vec<String>> {
    let queries = source?.as_array()?.iter().filter_map(Value::as_str);
    let queries: Vec<_> = queries.map(str::to_owned).collect();
    (!queries.is_empty()).then_some(queries)
}

fn raw_queries(content: &Content) -> Option<Vec<String>> {
    let mut raw = content.raw.all::<Value>();
    raw.find_map(|raw| queries(raw.get("queries")))
}

/// True when an action has the form that the service takes.
fn is_action(action: &Value) -> bool {
    let has = |key: &str| action.get(key).is_some_and(Value::is_string);
    match action.get("type").and_then(Value::as_str) {
        Some("search" | "open_page") => true,
        Some("find_in_page") => has("pattern") && has("url"),
        _ => false,
    }
}

/// A search that is ready for its item.
struct Done {
    call: Option<Pending>,
    tool: String,
    call_id: String,
    result: JsonMap,
    /// The questions that only the result knows.
    queries: Option<Vec<String>>,
    status: &'static str,
}

fn end_status(status: Option<&str>, default: &'static str) -> &'static str {
    match status {
        Some("completed") => "completed",
        Some("incomplete") => "incomplete",
        Some("failed") => "failed",
        _ => default,
    }
}

impl Output {
    pub(super) fn search_call(
        &mut self,
        content: &Content,
        call: &SearchCall,
        source: Option<&str>,
    ) -> Result<()> {
        self.close(false);
        let source = source.map(str::to_owned);
        let place = self
            .searches
            .place(source.as_deref(), &call.tool_name, &call.call_id);
        if place.is_some() {
            return Err(Failure::broken(format!(
                "Duplicate pending {} call id.",
                call.tool_name
            )));
        }
        let mut arguments = arguments(call.arguments.as_ref());
        if call.tool_name == FILE {
            let given = queries(arguments.get("queries")).or_else(|| raw_queries(content));
            arguments.insert("queries".to_owned(), json!(given.unwrap_or_default()));
        }
        self.searches.pending.push(Pending {
            call_id: call.call_id.clone(),
            tool_name: call.tool_name.clone(),
            source,
            arguments,
            status: call.status.clone(),
        });
        self.searches.save(&mut self.answer.notes);
        Ok(())
    }

    pub(super) fn search_result(
        &mut self,
        content: &Content,
        result: &SearchResult,
        source: Option<&str>,
    ) {
        self.close(false);
        let source = source.map(str::to_owned);
        let (tool, call_id) = (&result.tool_name, &result.call_id);
        let place = self.searches.place(source.as_deref(), tool, call_id);
        let call = place.map(|place| self.searches.pending.remove(place));
        self.searches.save(&mut self.answer.notes);
        let status = result.status.as_deref().filter(|status| !status.is_empty());
        let asked = call.as_ref().and_then(|call| call.status.as_deref());
        let result = payload(result.result.as_ref());
        let known = queries(result.get("queries"))
            .or_else(|| queries(own(content, "search_queries", None)))
            .or_else(|| raw_queries(content));
        self.search(Done {
            status: end_status(status.or(asked), "completed"),
            tool: tool.clone(),
            call_id: call_id.clone(),
            queries: known,
            result,
            call,
        });
    }

    /// Writes the questions that never got a result.
    pub(super) fn close_searches(&mut self) {
        let pending = std::mem::take(&mut self.searches.pending);
        self.searches.save(&mut self.answer.notes);
        for call in pending {
            self.search(Done {
                status: end_status(call.status.as_deref(), "incomplete"),
                tool: call.tool_name.clone(),
                call_id: call.call_id.clone(),
                result: JsonMap::new(),
                queries: None,
                call: Some(call),
            });
        }
    }

    fn search(&mut self, done: Done) {
        let Done {
            call,
            tool,
            call_id,
            result,
            queries: known,
            status,
        } = done;
        let asked = call.map_or_default(|call| call.arguments);
        let (kind, prefix) = if tool == FILE {
            ("file_search_call", "fs")
        } else {
            ("web_search_call", "ws")
        };
        let detail = if tool == FILE {
            let queries = known.or_else(|| queries(asked.get("queries")));
            ("queries", json!(queries.unwrap_or_default()))
        } else {
            let action = result.get("action").cloned();
            let mut actions = action.into_iter().chain([Value::Object(asked)]);
            let Some(action) = actions.find(is_action) else {
                tracing::warn!(
                    "Omitting native web search output without a valid provider action."
                );
                return;
            };
            ("action", action)
        };
        let is_free = ids::is_valid(&call_id)
            && !self.searches.ids.contains(&call_id)
            && !self.answer.has_item(&call_id);
        let id = if is_free {
            call_id
        } else {
            if !call_id.is_empty() {
                tracing::warn!("Remapping the id of a search of the provider that does not fit.");
            }
            self.answer.new_id(prefix)
        };
        self.searches.ids.insert(id.clone());
        let item = |status: &str| {
            let (key, value) = detail.clone();
            fields([
                ("type", json!(kind)),
                ("id", json!(id)),
                ("status", json!(status)),
                (key, value),
            ])
        };
        let index = self.answer.begin(item("in_progress"));
        let mut steps = vec!["in_progress", "searching"];
        if status == "completed" {
            steps.push("completed");
        }
        for step in steps {
            let name = format!("response.{kind}.{step}");
            self.answer.event(&name, || {
                [("item_id", json!(id)), ("output_index", json!(index))]
            });
        }
        let mut item = item(status);
        if let Some(Value::Array(results)) = result.get("results").filter(|_| tool == FILE) {
            let results = results.iter().filter(|entry| entry.is_object());
            item.insert("results".to_owned(), results.cloned().collect());
        }
        self.answer.finish(index, item, Map::new());
    }
}
