//! Answers in the storage of a Foundry project.

use std::fmt;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{
    ProjectStorage, StorageRequest, StoreError, StoreErrorKind, StoreResult,
};
use agent_framework_transport::encoded;
use http::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ItemPage, ResponseOwner, ResponseStore, id_of};
use crate::request::into_map;

/// Answers in the storage of a Foundry project. The service keeps the answers of each user apart.
#[derive(Clone)]
pub struct ServiceResponses(ProjectStorage);

impl fmt::Debug for ServiceResponses {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ServiceResponses")
    }
}

fn no_form() -> StoreError {
    let text = "The Foundry storage answered with something that this version cannot read.";
    StoreError::new(StoreErrorKind::Unavailable, text)
}

fn read<T: for<'de> Deserialize<'de>>(value: Value) -> StoreResult<T> {
    serde_json::from_value(value).map_err(|_| no_form())
}

/// `None` in place of the error for something that is not there.
fn found<T>(result: StoreResult<T>) -> StoreResult<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == StoreErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl ServiceResponses {
    /// Uses this connection.
    #[must_use]
    pub const fn new(storage: ProjectStorage) -> Self {
        Self(storage)
    }
}

fn path(id: &str) -> String {
    format!("responses/{}", encoded(id))
}

impl ResponseStore for ServiceResponses {
    fn create<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
        input: Vec<JsonMap>,
        history: Vec<String>,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            let body =
                json!({"response": response, "input_items": input, "history_item_ids": history});
            let request = StorageRequest::new("responses", owner.call.as_ref()).with_body(body);
            self.0.send(Method::POST, &request).await.map(drop)
        })
    }

    fn get<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<JsonMap>>> {
        Box::pin(async move {
            let request = StorageRequest::new(path(id), owner.call.as_ref());
            let response = found(self.0.send(Method::GET, &request).await)?;
            let read = |response| into_map(response).ok_or_else(no_form);
            response.map(read).transpose()
        })
    }

    fn update<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            let request = StorageRequest::new(path(id_of(&response)), owner.call.as_ref());
            let request = request.with_body(Value::Object(response));
            self.0.send(Method::POST, &request).await.map(drop)
        })
    }

    fn delete<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let request = StorageRequest::new(path(id), owner.call.as_ref());
            let deleted = found(self.0.send(Method::DELETE, &request).await)?;
            Ok(deleted.is_some())
        })
    }

    fn input_items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
        page: ItemPage,
    ) -> BoxFuture<'a, StoreResult<Option<Vec<JsonMap>>>> {
        #[derive(Deserialize)]
        struct Page {
            #[serde(default)]
            data: Vec<JsonMap>,
        }
        Box::pin(async move {
            let order = if page.is_ascending { "asc" } else { "desc" };
            let mut query = format!("&limit={}&order={order}", page.limit);
            for (name, mark) in [("after", &page.after), ("before", &page.before)] {
                if let Some(mark) = mark {
                    query = format!("{query}&{name}={}", encoded(mark));
                }
            }
            let path = format!("{}/input_items", path(id));
            let request = StorageRequest {
                query,
                ..StorageRequest::new(path, owner.call.as_ref())
            };
            let items = found(self.0.send(Method::GET, &request).await)?;
            let page: Option<Page> = items.map(read).transpose()?;
            Ok(page.map(|page| page.data))
        })
    }

    fn items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        ids: &'a [String],
    ) -> BoxFuture<'a, StoreResult<Vec<Option<JsonMap>>>> {
        Box::pin(async move {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let request = StorageRequest::new("items/batch/retrieve", owner.call.as_ref());
            let request = request.with_body(json!({"item_ids": ids}));
            read(self.0.send(Method::POST, &request).await?)
        })
    }

    fn history<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        previous: Option<&'a str>,
        conversation: Option<&'a str>,
        limit: Option<usize>,
    ) -> BoxFuture<'a, StoreResult<Vec<String>>> {
        Box::pin(async move {
            // The storage gives all with -1.
            let limit = limit.map_or(-1, |limit| i64::try_from(limit).unwrap_or(-1));
            let mut query = format!("&limit={limit}");
            for (name, id) in [
                ("previous_response_id", previous),
                ("conversation_id", conversation),
            ] {
                if let Some(id) = id {
                    query = format!("{query}&{name}={}", encoded(id));
                }
            }
            let request = StorageRequest {
                query,
                ..StorageRequest::new("history/item_ids", owner.call.as_ref())
            };
            read(self.0.send(Method::GET, &request).await?)
        })
    }
}
