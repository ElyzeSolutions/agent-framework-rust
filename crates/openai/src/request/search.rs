//! Searches that the service made: a call and its result become one item again.

use agent_framework_core::types::{
    Arguments, Content, ContentKind, Error, ErrorKind, JsonMap, Letters, Result, SearchCall,
    SearchResult, get_property, spaced_json,
};
use serde_json::Value;

use super::item::{Item, not_empty, raw_item};

/// The tool and the call id. The same id for two tools is two searches.
pub(super) type Key<'a> = (&'a str, &'a str);

/// One side of a search.
#[derive(Clone, Copy)]
pub(super) enum Side<'a> {
    Call(&'a Content, &'a SearchCall),
    Result(&'a Content, &'a SearchResult),
}

impl<'a> Side<'a> {
    /// The search in a content. Other tools have no form at this service.
    pub(super) fn of(content: &'a Content) -> Option<Self> {
        let side = match &content.kind {
            ContentKind::SearchCall(call) => Self::Call(content, call),
            ContentKind::SearchResult(result) => Self::Result(content, result),
            _ => return None,
        };
        matches!(side.key().0, "file_search" | "web_search").then_some(side)
    }

    pub(super) fn key(&self) -> Key<'a> {
        match self {
            Self::Call(_, call) => (&call.tool_name, &call.call_id),
            Self::Result(_, result) => (&result.tool_name, &result.call_id),
        }
    }

    /// False for a search that cannot go back, so it does not need its reasoning.
    pub(super) fn is_replayable(&self) -> bool {
        let (tool, id) = self.key();
        let has_action = || match self {
            Self::Call(content, call) => action(Some((content, call)), None).is_some(),
            Self::Result(content, result) => action(None, Some((content, result))).is_some(),
        };
        !id.is_empty() && (tool != "web_search" || has_action())
    }
}

type Call<'a> = Option<(&'a Content, &'a SearchCall)>;
type Found<'a> = Option<(&'a Content, &'a SearchResult)>;

/// The item of a search. A web search without a valid action has none.
pub(super) fn item(call: Call<'_>, found: Found<'_>) -> Result<Option<Value>> {
    let key = match (call, found) {
        (_, Some((_, result))) => (result.tool_name.as_str(), result.call_id.as_str()),
        (Some((_, call)), None) => (call.tool_name.as_str(), call.call_id.as_str()),
        (None, None) => return Ok(None),
    };
    if key.0 == "file_search" {
        // The service refuses broken arguments of a file search only.
        let arguments =
            call.map_or_else(|| Ok(JsonMap::new()), |(_, call)| strict_arguments(call))?;
        return file_search(key.1, call, found, &arguments).map(Some);
    }
    let status = status(call, found)?;
    Ok(action(call, found).map(|action| {
        Item::new("web_search_call")
            .with("id", key.1)
            .with("status", status)
            .with("action", action.clone())
            .into()
    }))
}

fn status(call: Call<'_>, found: Found<'_>) -> Result<String> {
    let own = found
        .and_then(|(_, result)| not_empty(result.status.as_deref()))
        .or_else(|| not_empty(call?.1.status.as_deref()));
    let raw = raw(call, found).and_then(|raw| raw.get("status"));
    let raw = raw.filter(|status| super::item::is_set(status));
    let default = if found.is_some() {
        "completed"
    } else {
        "incomplete"
    };
    let status = own.or_else(|| raw.map_or(Some(default), Value::as_str));
    match status {
        Some(name @ ("in_progress" | "searching" | "completed" | "incomplete" | "failed")) => {
            Ok(name.to_owned())
        }
        Some(name) => Err(wrong(format!(
            "Native search replay has an unsupported status: '{name}'."
        ))),
        None => Err(wrong(
            "Native search replay has an unsupported status: it is not a text.",
        )),
    }
}

/// The item of the service: of the result when there is one, else of the call.
fn raw<'a>(call: Call<'a>, found: Found<'a>) -> Option<&'a JsonMap> {
    let content = found
        .map(|(content, _)| content)
        .or(call.map(|(content, _)| content));
    raw_item(content?)
}

fn object(result: &SearchResult) -> Option<&JsonMap> {
    result.result.as_ref()?.as_object()
}

fn strict_arguments(call: &SearchCall) -> Result<JsonMap> {
    match &call.arguments {
        None => Ok(JsonMap::new()),
        Some(Arguments::Map(map)) => Ok(map.clone()),
        Some(Arguments::Text(text)) => match serde_json::from_str(text) {
            Ok(Value::Object(map)) => Ok(map),
            Ok(_) => Ok(JsonMap::new()),
            Err(error) => {
                let text = "Native search call arguments must be a JSON object.";
                Err(wrong(text).with_source(error))
            }
        },
    }
}

fn file_search(id: &str, call: Call<'_>, found: Found<'_>, arguments: &JsonMap) -> Result<Value> {
    let status = status(call, found)?;
    let raw = raw(call, found);
    let own = found.and_then(|(_, result)| object(result));
    let kept = found.and_then(|(content, _)| {
        get_property(&content.additional_properties, "openai", "search_queries")
    });
    let queries = queries([
        kept,
        own.and_then(|own| own.get("queries")),
        raw.and_then(|raw| raw.get("queries")),
        arguments.get("queries"),
    ])?;
    let results = own.and_then(|own| own.get("results"));
    let results = results.or_else(|| raw?.get("results"));
    match results {
        Some(found) if !found.is_null() => Ok(Item::new("file_search_call")
            .with("id", id)
            .with("status", status)
            .with("queries", queries.clone())
            .with("results", found.clone())
            .into()),
        _ => Ok(as_text(id, &status, queries, results.is_some())),
    }
}

/// The first list with a query. A list without one counts only when no other source has a list.
fn queries(sources: [Option<&Value>; 4]) -> Result<&Value> {
    let mut found = None;
    for source in sources.into_iter().flatten() {
        let Some(list) = source.as_array() else {
            if source.is_null() {
                continue;
            }
            return Err(wrong(
                "Stateless file search replay requires valid original queries.",
            ));
        };
        if !list.iter().all(Value::is_string) {
            return Err(wrong(
                "Stateless file search replay requires valid original queries.",
            ));
        }
        if !list.is_empty() {
            return Ok(source);
        }
        found.get_or_insert(source);
    }
    found.ok_or_else(|| {
        wrong(
            "Stateless file search replay requires the original queries. Use service-side continuation or preserve the search \
             call.",
        )
    })
}

/// The service looks up an item without results in its store, and finds nothing. So the model reads what is known as a text.
fn as_text(id: &str, status: &str, queries: &Value, has_results: bool) -> Value {
    let json = |value: &Value| spaced_json(value, Letters::Ascii, false);
    // Written by hand: the order of the keys is a part of the text.
    let text = format!(
        "{{\"type\": \"file_search_call\", \"id\": {}, \"status\": \"{status}\", \"queries\": {}{}}}",
        json(&id.into()),
        json(queries),
        if has_results {
            ", \"results\": null"
        } else {
            ""
        },
    );
    Item::new("message")
        .with("role", "assistant")
        .with("content", text)
        .into()
}

/// What a web search did: the first valid description of it.
fn action(call: Call<'_>, found: Found<'_>) -> Option<Value> {
    let raw = |content: &Content| raw_item(content)?.get("action").cloned();
    let of_result = || {
        let (content, result) = found?;
        let own = object(result).and_then(|own| own.get("action"));
        let own = own.filter(|action| is_action(action)).cloned();
        own.or_else(|| raw(content).filter(is_action))
    };
    let of_call = || {
        let (content, call) = call?;
        let own = match &call.arguments {
            Some(Arguments::Map(map)) => Some(Value::Object(map.clone())),
            Some(Arguments::Text(text)) => serde_json::from_str(text).ok(),
            None => None,
        };
        own.filter(is_action)
            .or_else(|| raw(content).filter(is_action))
    };
    of_result().or_else(of_call)
}

fn is_action(action: &Value) -> bool {
    let has_text = |key: &str| action.get(key).is_some_and(Value::is_string);
    match action.get("type").and_then(Value::as_str) {
        Some("search" | "open_page") => true,
        Some("find_in_page") => has_text("pattern") && has_text("url"),
        _ => false,
    }
}

pub(super) fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
