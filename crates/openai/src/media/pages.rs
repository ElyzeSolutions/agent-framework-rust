//! A list that the service gives in pages.

use std::sync::Arc;

use agent_framework_core::ModelCallInfo;
use agent_framework_core::types::{Error, JsonMap, Result};
use futures_util::stream::{self, BoxStream, StreamExt as _, TryStreamExt as _};
use http::Method;
use serde_json::Value;

use super::connection::{Call, Connection, until_stop};
use crate::response::json::Fields as _;

/// What to ask for.
pub(super) struct Pages {
    pub(super) connection: Arc<Connection>,
    /// An error of the path is the first item of the list.
    pub(super) path: Result<String>,
    pub(super) query: Vec<(String, String)>,
    /// The most items of the whole list.
    pub(super) limit: Option<usize>,
    /// The most items that the service gives in one page.
    pub(super) longest_page: usize,
    pub(super) extra: JsonMap,
    pub(super) call: ModelCallInfo,
}

/// The place in the list.
enum Place {
    Start,
    After(String),
    End,
}

impl Pages {
    /// Reads page after page. A page is asked for only when a reader needs it.
    pub(super) fn read<T: Send + 'static>(
        self,
        item: impl Fn(&Value) -> Option<T> + Send + Sync + 'static,
    ) -> BoxStream<'static, Result<T>> {
        let limit = self.limit.unwrap_or(usize::MAX);
        let pages = stream::try_unfold(
            (self, Place::Start, limit),
            |(pages, place, left)| async move {
                if left == 0 || matches!(place, Place::End) {
                    return Ok::<_, Error>(None);
                }
                let (items, place) = pages.page(&place, left).await?;
                let left = left.saturating_sub(items.len());
                Ok(Some((items, (pages, place, left))))
            },
        );
        let items = pages.map_ok(move |items: Vec<Value>| {
            let items: Vec<_> = items.iter().filter_map(&item).map(Ok::<_, Error>).collect();
            stream::iter(items)
        });
        items.try_flatten().take(limit).boxed()
    }

    async fn page(&self, place: &Place, left: usize) -> Result<(Vec<Value>, Place)> {
        let mut query = self.query.clone();
        if self.limit.is_some() {
            let size = left.min(self.longest_page);
            query.push(("limit".to_owned(), size.to_string()));
        }
        if let Place::After(id) = place {
            query.push(("after".to_owned(), id.clone()));
        }
        let path = self.path.as_ref().map_err(Error::clone)?;
        let about = Call::new(&self.extra, &self.call);
        let request = self.connection.ask(Method::GET, path, query, about)?;
        let work = self.connection.json::<Value>(request);
        let page = until_stop(&self.call.stop, work).await?;
        let items = page.list("data").to_vec();
        let last = page.name("last_id");
        let last = last.or_else(|| items.last()?.name("id"));
        let more = page.field("has_more").and_then(Value::as_bool) == Some(true);
        // A service that gives the same page again would never end.
        let is_new = |id: &String| !matches!(place, Place::After(old) if old == id);
        let next = last.filter(|id| more && !items.is_empty() && is_new(id));
        Ok((items, next.map_or(Place::End, Place::After)))
    }
}
