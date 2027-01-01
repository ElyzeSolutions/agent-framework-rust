//! The Vector Stores API.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Raw, Result};
use agent_framework_media::ServiceInfo;
use agent_framework_media::stores::{
    FileCounts, NewVectorStore, StoreFile, StoreFileList, StoreList, StoreOptions, StoredFile,
    StoredFileStatus, VectorStoreClient, VectorStoreInfo,
};
use http::Method;
use serde_json::{Value, json};

use super::client;
use super::connection::{Call, Connection, Found, fields, part, until_stop, wrong};
use super::files::is_deleted;
use super::pages::Pages;
use crate::client::Api;
use crate::response::json::Fields as _;
use agent_framework_transport::utc;

/// The settings of the Vector Stores API. It has no model.
static STORES: Api = Api {
    openai_models: &[],
    azure_models: &[],
    azure_version: "preview",
    by_deployment: false,
};

const DAY: Duration = Duration::from_hours(24);

/// Makes files ready for the file search of the service. A clone is the same client.
///
/// The service deletes a store that nobody used for a number of whole days, so
/// [`expires_after`](NewVectorStore::expires_after) is rounded up to days. The open option `chunking_strategy` says how the service cuts
/// the files.
///
/// Everybody with the key of your project can search in its stores. Make one store for each group of people with the same rights.
#[derive(Clone)]
pub struct OpenAiVectorStoreClient(Arc<Connection>);

/// What a builder has only for vector stores.
#[derive(Debug, Default)]
pub struct VectorStoresApi(());

client!(
    OpenAiVectorStoreClient,
    OpenAiVectorStoreClientBuilder,
    VectorStoresApi,
    &STORES,
    "work with the vector stores"
);

impl OpenAiVectorStoreClientBuilder {
    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiVectorStoreClient> {
        Ok(OpenAiVectorStoreClient(self.open()?.0))
    }
}

fn about(options: &StoreOptions) -> Call<'_> {
    Call::new(&options.extra, &options.call)
}

fn path(id: &str) -> Result<String> {
    Ok(format!("vector_stores/{}", part(id)?))
}

fn no_id() -> Error {
    let text = "The service gave no id for the vector store or its file.";
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}

impl Connection {
    async fn create(&self, store: NewVectorStore, about: Call<'_>) -> Result<VectorStoreInfo> {
        let days = store.expires_after.map(days).transpose()?;
        let expires = days.map(|days| json!({"anchor": "last_active_at", "days": days}));
        let metadata = Some(store.metadata).filter(|metadata| !metadata.is_empty());
        let files = Some(store.file_ids).filter(|files| !files.is_empty());
        let known = [
            ("name", store.name.map(Value::from)),
            ("file_ids", files.map(Value::from)),
            ("expires_after", expires),
            ("metadata", metadata.map(Value::from)),
        ];
        let request = self.post("vector_stores", None, &fields(known, about.extra), about)?;
        read(self.json(request).await?).ok_or_else(no_id)
    }

    async fn add_file(&self, id: &str, file: StoreFile, about: Call<'_>) -> Result<StoredFile> {
        let attributes = Some(file.attributes).filter(|values| !values.is_empty());
        let known = [
            ("file_id", Some(file.id.into())),
            ("attributes", attributes.map(Value::from)),
        ];
        let path = format!("{}/files", path(id)?);
        let request = self.post(&path, None, &fields(known, about.extra), about)?;
        read_file(self.json(request).await?).ok_or_else(no_id)
    }

    async fn at(&self, method: Method, path: Result<String>, about: Call<'_>) -> Found<Value> {
        self.found(self.ask(method, &path?, Vec::new(), about)?)
            .await
    }

    async fn delete(&self, path: Result<String>, about: Call<'_>) -> Result<bool> {
        let found = self.at(Method::DELETE, path, about).await?;
        Ok(found.is_some_and(|answer| is_deleted(&answer)))
    }
}

fn days(time: Duration) -> Result<u64> {
    let days = time.as_nanos().div_ceil(DAY.as_nanos());
    if days == 0 {
        return Err(wrong("A vector store must stay for at least one day."));
    }
    Ok(u64::try_from(days).unwrap_or(u64::MAX))
}

impl VectorStoreClient for OpenAiVectorStoreClient {
    fn info(&self) -> &ServiceInfo {
        &self.0.info
    }

    fn create(
        &self,
        store: NewVectorStore,
        options: StoreOptions,
    ) -> BoxFuture<'_, Result<VectorStoreInfo>> {
        Box::pin(async move {
            let work = self.0.create(store, about(&options));
            until_stop(&options.call.stop, work).await
        })
    }

    fn find<'a>(
        &'a self,
        id: &'a str,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<Option<VectorStoreInfo>>> {
        Box::pin(async move {
            let work = self.0.at(Method::GET, path(id), about(&options));
            Ok(until_stop(&options.call.stop, work).await?.and_then(read))
        })
    }

    fn list(&self, options: StoreOptions) -> StoreList {
        let path = Ok("vector_stores".to_owned());
        pages(&self.0, path, options).read(|store| read(store.clone()))
    }

    fn delete<'a>(&'a self, id: &'a str, options: StoreOptions) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let work = self.0.delete(path(id), about(&options));
            until_stop(&options.call.stop, work).await
        })
    }

    fn add_file<'a>(
        &'a self,
        id: &'a str,
        file: StoreFile,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<StoredFile>> {
        Box::pin(async move {
            let work = self.0.add_file(id, file, about(&options));
            until_stop(&options.call.stop, work).await
        })
    }

    fn files(&self, id: &str, options: StoreOptions) -> StoreFileList {
        let path = path(id).map(|path| format!("{path}/files"));
        pages(&self.0, path, options).read(|file| read_file(file.clone()))
    }

    fn remove_file<'a>(
        &'a self,
        id: &'a str,
        file_id: &'a str,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let path = path(id).and_then(|path| Ok(format!("{path}/files/{}", part(file_id)?)));
            let work = self.0.delete(path, about(&options));
            until_stop(&options.call.stop, work).await
        })
    }
}

fn pages(connection: &Arc<Connection>, path: Result<String>, options: StoreOptions) -> Pages {
    Pages {
        connection: Arc::clone(connection),
        path,
        query: Vec::new(),
        limit: options.limit,
        longest_page: 100,
        extra: options.extra,
        call: options.call,
    }
}

fn read(store: Value) -> Option<VectorStoreInfo> {
    let counts = store.field("file_counts").unwrap_or(&Value::Null);
    let count = |name| counts.field(name).and_then(Value::as_u64).unwrap_or(0);
    Some(VectorStoreInfo {
        id: store.name("id")?,
        name: store.name("name"),
        files: FileCounts {
            in_progress: count("in_progress"),
            completed: count("completed"),
            failed: count("failed"),
            cancelled: count("cancelled"),
            total: count("total"),
        },
        is_expired: store.text("status") == Some("expired"),
        size: store.field("usage_bytes").and_then(Value::as_u64),
        created_at: store.field("created_at").and_then(|at| utc(at.as_f64()?)),
        additional_properties: match store.field("metadata") {
            Some(Value::Object(metadata)) => metadata.clone(),
            _ => JsonMap::new(),
        },
        raw: Raw::new(store),
    })
}

fn read_file(file: Value) -> Option<StoredFile> {
    let problem = file.field("last_error");
    Some(StoredFile {
        id: file.name("id")?,
        status: match file.text("status") {
            Some("completed") => StoredFileStatus::Completed,
            Some("failed") => StoredFileStatus::Failed,
            Some("cancelled") => StoredFileStatus::Cancelled,
            _ => StoredFileStatus::InProgress,
        },
        problem: problem.and_then(|problem| problem.name("message")),
        attributes: match file.field("attributes") {
            Some(Value::Object(attributes)) => attributes.clone(),
            _ => JsonMap::new(),
        },
        raw: Raw::new(file),
    })
}
