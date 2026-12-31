//! One page of a list.

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{HostError, HostResult};
use serde_json::{Value, json};

/// The items that a page has without a limit.
const USUAL: i64 = 20;
/// The most items of a page.
const MOST: i64 = 100;

/// Which part of a list a caller wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// How many items at most: 1 to 100.
    pub limit: usize,
    /// The newest item is the first one.
    pub newest_first: bool,
    /// Only items behind the one with this id, in the wanted order. An id that is not in the list counts as no id.
    pub after: Option<String>,
    /// Only items in front of the one with this id, in the wanted order.
    pub before: Option<String>,
}

impl Default for Page {
    /// The 20 newest items.
    fn default() -> Self {
        Self {
            limit: 20,
            newest_first: true,
            after: None,
            before: None,
        }
    }
}

impl Page {
    /// The items from the oldest one on, behind the one with this id.
    #[must_use]
    pub fn oldest_first(after: Option<String>) -> Self {
        Self {
            limit: 100,
            newest_first: false,
            after,
            before: None,
        }
    }

    /// Reads the page from the query of an address: `limit`, `order`, `after` and `before`.
    ///
    /// # Errors
    ///
    /// `limit` is not a positive number, or `order` is unknown.
    pub fn read(query: &[(String, String)]) -> HostResult<Self> {
        let find = |name: &str| {
            let mut fields = query.iter();
            let found = fields.find(|(key, value)| key == name && !value.is_empty());
            found.map(|(_, value)| value.clone())
        };
        let limit = match find("limit") {
            None => USUAL,
            Some(text) => {
                let limit = text.parse::<i64>().ok().filter(|limit| *limit >= 1);
                limit.ok_or_else(|| invalid("limit", "must be a positive whole number"))?
            }
        };
        let newest_first = match find("order") {
            None => true,
            Some(order) if order.eq_ignore_ascii_case("desc") => true,
            Some(order) if order.eq_ignore_ascii_case("asc") => false,
            Some(_) => return Err(invalid("order", "must be 'asc' or 'desc'")),
        };
        Ok(Self {
            limit: usize::try_from(limit.min(MOST)).unwrap_or(1),
            newest_first,
            after: find("after"),
            before: find("before"),
        })
    }

    /// Cuts the page out of a list whose oldest item is the first one, and says whether there are more items behind it.
    pub fn cut<T: Clone>(&self, items: &[T], id: impl Fn(&T) -> &str) -> Part<T> {
        let ordered = |at: usize| {
            let at = if self.newest_first {
                items.len().checked_sub(at + 1)?
            } else {
                at
            };
            items.get(at)
        };
        let find = |wanted: &Option<String>| {
            let wanted = wanted.as_deref()?;
            (0..items.len()).find(|at| ordered(*at).is_some_and(|item| id(item) == wanted))
        };
        let start = find(&self.after).map_or(0, |at| at + 1);
        let end = find(&self.before).unwrap_or(items.len());
        let limit = self.limit.clamp(1, 100);
        Part {
            items: (start..end)
                .take(limit)
                .filter_map(ordered)
                .cloned()
                .collect(),
            has_more: end.saturating_sub(start) > limit,
        }
    }
}

fn invalid(field: &'static str, text: &str) -> HostError {
    HostError::invalid(format!("`{field}` {text}"))
        .with_code("invalid_value")
        .with_param(field)
}

/// A page of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Part<T> {
    /// The items in the wanted order.
    pub items: Vec<T>,
    /// Whether there are more items behind the last one.
    pub has_more: bool,
}

/// The JSON of a list.
pub(crate) fn list(items: &[Value], has_more: bool) -> Value {
    let id = |item: Option<&Value>| item.and_then(|item| item.get("id")).cloned();
    json!({
        "object": "list",
        "first_id": id(items.first()),
        "last_id": id(items.last()),
        "has_more": has_more,
        "data": items,
    })
}

/// The answer after something was deleted.
pub(crate) fn deleted(object: &str, id: &str) -> Value {
    json!({"id": id, "object": object, "deleted": true})
}

/// Notes of a caller: names with texts.
pub(crate) fn metadata(body: &JsonMap) -> HostResult<JsonMap> {
    match body.get("metadata") {
        None | Some(Value::Null) => Ok(JsonMap::new()),
        Some(Value::Object(fields)) if fields.values().all(Value::is_string) => Ok(fields.clone()),
        Some(_) => Err(
            HostError::invalid("`metadata` must be an object whose values are strings")
                .with_param("metadata"),
        ),
    }
}
