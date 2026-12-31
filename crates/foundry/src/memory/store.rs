//! The requests to a memory store.

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_openai::response::ServiceError;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::project::{FoundryProject, encoded};

/// The service offers memory stores as a preview.
const PREVIEW: &[(&str, &str)] = &[("foundry-features", "MemoryStores=V1Preview")];

/// One memory store of a project.
pub(super) struct Store {
    pub(super) project: FoundryProject,
    pub(super) name: String,
}

pub(super) struct Found {
    pub(super) search_id: Option<String>,
    pub(super) memories: Vec<String>,
}

/// How far an update is.
pub(super) enum Progress {
    Waits,
    Done,
}

impl Store {
    /// Without items, the service gives what it knows about the person in general.
    pub(super) async fn search(
        &self,
        scope: &str,
        items: Vec<Value>,
        previous: Option<String>,
        max_memories: Option<u32>,
    ) -> Result<Found> {
        let items = Some(items).filter(|items| !items.is_empty());
        let body = body([
            ("scope", Some(scope.into())),
            ("items", items.map(Value::Array)),
            ("previous_search_id", previous.map(Value::String)),
            (
                "options",
                max_memories.map(|max| json!({"max_memories": max})),
            ),
        ]);
        let found = self.act("search_memories", &body).await?;
        let memories = found.get("memories").and_then(Value::as_array);
        let memories = memories.into_iter().flatten();
        let memories = memories.filter_map(|it| it.pointer("/memory_item/content")?.as_str());
        Ok(Found {
            search_id: text(&found, "search_id"),
            memories: memories.map(str::to_owned).collect(),
        })
    }

    /// Gives the id of the update. The service works on it later.
    pub(super) async fn update(
        &self,
        scope: &str,
        items: Vec<Value>,
        previous: Option<String>,
        delay: u32,
    ) -> Result<Option<String>> {
        let body = body([
            ("scope", Some(scope.into())),
            ("items", Some(items.into())),
            ("previous_update_id", previous.map(Value::String)),
            ("update_delay", Some(delay.into())),
        ]);
        let update = self.act("update_memories", &body).await?;
        Ok(text(&update, "update_id"))
    }

    pub(super) async fn progress(&self, update_id: &str) -> Result<Progress> {
        let path = format!("{}/updates/{}", self.path(), encoded(update_id));
        let update = self.call(Method::GET, &path, None).await?;
        match text(&update, "status").as_deref().unwrap_or_default() {
            "completed" | "superseded" => Ok(Progress::Done),
            "queued" | "in_progress" => Ok(Progress::Waits),
            "failed" => {
                let part = |name| update.pointer(name).and_then(Value::as_str);
                let code = part("/error/code").unwrap_or("no code");
                let message = part("/error/message").unwrap_or("no message");
                Err(failed(&format!(
                    "The update of the memories failed: {message} ({code})"
                )))
            }
            _ => Err(failed(
                "The update of the memories has a status that this version does not know.",
            )),
        }
    }

    /// Deletes all memories of this scope. A scope without memories is no error.
    pub(super) async fn delete_scope(&self, scope: &str) -> Result<()> {
        match self.act("delete_scope", &json!({"scope": scope})).await {
            Err(error) if !has_status(&error, StatusCode::NOT_FOUND) => Err(error),
            _ => Ok(()),
        }
    }

    /// `true` when this call made the store.
    pub(super) async fn create_if_missing(
        &self,
        chat_model: &str,
        embedding_model: &str,
        description: Option<&str>,
    ) -> Result<bool> {
        match self.call(Method::GET, &self.path(), None).await {
            Ok(_) => return Ok(false),
            Err(error) if has_status(&error, StatusCode::NOT_FOUND) => {}
            Err(error) => return Err(error),
        }
        let definition = json!({
            "kind": "default",
            "chat_model": chat_model,
            "embedding_model": embedding_model,
        });
        let body = body([
            ("name", Some(self.name.as_str().into())),
            ("definition", Some(definition)),
            ("description", description.map(Value::from)),
        ]);
        match self.call(Method::POST, "memory_stores", Some(&body)).await {
            Ok(_) => Ok(true),
            // Another program made it in the meantime.
            Err(error) if has_status(&error, StatusCode::CONFLICT) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn path(&self) -> String {
        format!("memory_stores/{}", encoded(&self.name))
    }

    async fn act(&self, action: &str, body: &Value) -> Result<Value> {
        let path = format!("{}:{action}", self.path());
        self.call(Method::POST, &path, Some(body)).await
    }

    async fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        mark_feature_used(features::FOUNDRY_MEMORY);
        let path = format!("{path}?api-version=v1");
        self.project.call(method, &path, body, PREVIEW).await
    }
}

/// An object with the fields that have a value.
fn body<const N: usize>(fields: [(&str, Option<Value>); N]) -> Value {
    let fields = fields.into_iter();
    let fields = fields.filter_map(|(name, value)| Some((name.to_owned(), value?)));
    Value::Object(fields.collect())
}

fn text(value: &Value, name: &str) -> Option<String> {
    let text = value.get(name)?.as_str()?;
    Some(text.to_owned()).filter(|text| !text.is_empty())
}

fn failed(text: &str) -> Error {
    Error::new(ErrorKind::Integration, text)
}

fn has_status(error: &Error, status: StatusCode) -> bool {
    let cause = error.downcast_ref::<ServiceError>();
    cause.is_some_and(|cause| cause.status == Some(status))
}

/// An error for the log. The text of the service can repeat the scope or a message of the person, so it stays out.
pub(super) fn for_log(error: &Error) -> String {
    match error.downcast_ref::<ServiceError>() {
        Some(cause) => {
            let status = cause.status.map(|status| status.as_u16());
            format!(
                "the service refused the request, status {status:?}, code {:?}, request {:?}",
                cause.code,
                cause.request_id()
            )
        }
        None => error.message().to_owned(),
    }
}
