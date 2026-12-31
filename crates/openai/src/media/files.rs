//! The Files API, and the files of the containers of the code interpreter.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Raw, Result};
use agent_framework_media::files::{FileClient, FileDownload, FileInfo, FileList, FileOptions};
use agent_framework_media::{FileData, ServiceInfo, extension_of, media_type_of};
use futures_util::{StreamExt as _, TryStreamExt as _, stream};
use http::Method;
use serde_json::Value;
use uuid::Uuid;

use super::client;
use super::connection::{Call, Connection, Found, fields, part, until_stop};
use super::form;
use super::pages::Pages;
use crate::client::Api;
use crate::response::json::Fields as _;
use agent_framework_transport::utc;

/// The settings of the Files API. It has no model.
static FILES: Api = Api {
    openai_models: &[],
    azure_models: &[],
    azure_version: "preview",
    by_deployment: false,
};

/// Keeps files at the service. A clone is the same client.
///
/// Without a scope, the files are in the Files API of your project, and everybody with its key can read them. With a scope, they are in
/// that container of the code interpreter.
///
/// A file that a client uploads without a purpose has the purpose `user_data`. The client holds a file in memory while it sends it, and
/// a download arrives in parts.
#[derive(Clone)]
pub struct OpenAiFileClient(Arc<Connection>, Option<Arc<str>>);

/// What a builder has only for files.
#[derive(Debug, Default)]
pub struct FilesApi {
    scope: Option<Arc<str>>,
}

client!(
    OpenAiFileClient,
    OpenAiFileClientBuilder,
    FilesApi,
    &FILES,
    "work with the files"
);

impl OpenAiFileClientBuilder {
    /// The container of a request that names none.
    #[must_use]
    pub fn scope(mut self, container_id: impl Into<Arc<str>>) -> Self {
        self.own.scope = Some(container_id.into()).filter(|id| !id.is_empty());
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiFileClient> {
        let (connection, own) = self.open()?;
        Ok(OpenAiFileClient(connection, own.scope))
    }
}

impl OpenAiFileClient {
    fn scope<'a>(&'a self, options: &'a FileOptions) -> Option<&'a str> {
        let own = options.scope.as_deref().filter(|id| !id.is_empty());
        own.or(self.1.as_deref())
    }

    /// The path of the list of files.
    fn path(&self, options: &FileOptions) -> Result<String> {
        match self.scope(options) {
            None => Ok("files".to_owned()),
            Some(container) => Ok(format!("containers/{}/files", part(container)?)),
        }
    }

    async fn upload(&self, file: FileData, options: &FileOptions) -> Result<FileInfo> {
        let scope = self.scope(options);
        let purpose = options.purpose.as_deref().unwrap_or("user_data");
        // A container has no purposes.
        let purpose = scope.is_none().then(|| purpose.into());
        let mut form = form::of(&fields([("purpose", purpose)], &options.extra));
        form::add_file(&mut form, "file", &file_name(&file), &file);
        drop(file);
        let about = Call::new(&options.extra, &options.call);
        let request = self.0.post_form(&self.path(options)?, None, form, about)?;
        let answer = self.0.json(request).await?;
        read(answer, scope).ok_or_else(|| {
            let text = "The service gave no id for the file.";
            Error::new(ErrorKind::IntegrationInvalidResponse, text)
        })
    }

    async fn find(&self, id: &str, options: &FileOptions) -> Found<FileInfo> {
        let path = format!("{}/{}", self.path(options)?, part(id)?);
        let about = Call::new(&options.extra, &options.call);
        let request = self.0.ask(Method::GET, &path, Vec::new(), about)?;
        let found = self.0.found(request).await?;
        Ok(found.and_then(|file| read(file, self.scope(options))))
    }

    async fn download(&self, id: &str, options: &FileOptions) -> Result<FileDownload> {
        // The bytes come without a name.
        let info = self.find(id, options).await?.ok_or_else(|| {
            let text = "The service does not have the file.";
            Error::new(ErrorKind::IntegrationInvalidRequest, text)
        })?;
        let path = format!("{}/{}/content", self.path(options)?, part(id)?);
        let about = Call::new(&options.extra, &options.call).accept("application/octet-stream");
        let request = self.0.ask(Method::GET, &path, Vec::new(), about)?;
        let answer = self.0.send(request).await?;
        // The bytes come after this work, so they need the stop too.
        let stop = options.call.stop.clone();
        let parts = (answer.body, Arc::clone(&self.0), stop);
        let body = stream::try_unfold(parts, |(mut body, connection, stop)| async move {
            let next = async {
                let part = body.try_next().await;
                part.map_err(|error| connection.broken(error))
            };
            let part = until_stop(&stop, next).await?;
            Ok(part.map(|part| (part, (body, connection, stop))))
        });
        Ok(FileDownload {
            media_type: Some(
                info.media_type
                    .unwrap_or_else(|| "application/octet-stream".to_owned()),
            ),
            name: info.name,
            body: body.boxed(),
        })
    }

    async fn delete(&self, id: &str, options: &FileOptions) -> Result<bool> {
        let path = format!("{}/{}", self.path(options)?, part(id)?);
        let about = Call::new(&options.extra, &options.call);
        let request = self.0.ask(Method::DELETE, &path, Vec::new(), about)?;
        let found = self.0.found(request).await?;
        Ok(found.is_some_and(|answer| is_deleted(&answer)))
    }
}

/// A good answer without the field means that the service did it.
pub(super) fn is_deleted(answer: &Value) -> bool {
    answer.field("deleted").and_then(Value::as_bool) != Some(false)
}

impl FileClient for OpenAiFileClient {
    fn info(&self) -> &ServiceInfo {
        &self.0.info
    }

    fn upload(&self, file: FileData, options: FileOptions) -> BoxFuture<'_, Result<FileInfo>> {
        Box::pin(async move {
            let work = self.upload(file, &options);
            until_stop(&options.call.stop, work).await
        })
    }

    fn download<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<FileDownload>> {
        Box::pin(async move {
            let work = self.download(id, &options);
            until_stop(&options.call.stop, work).await
        })
    }

    fn find<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<Option<FileInfo>>> {
        Box::pin(async move {
            let work = self.find(id, &options);
            until_stop(&options.call.stop, work).await
        })
    }

    fn list(&self, options: FileOptions) -> FileList {
        let scope = self.scope(&options).map(str::to_owned);
        let purpose = options.purpose.clone().filter(|_| scope.is_none());
        let query = purpose.map(|purpose| ("purpose".to_owned(), purpose));
        let pages = Pages {
            connection: Arc::clone(&self.0),
            path: self.path(&options),
            query: query.into_iter().collect(),
            limit: options.limit,
            longest_page: if scope.is_some() { 100 } else { 10_000 },
            extra: options.extra,
            call: options.call,
        };
        pages.read(move |file| read(file.clone(), scope.as_deref()))
    }

    fn delete<'a>(&'a self, id: &'a str, options: FileOptions) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let work = self.delete(id, &options);
            until_stop(&options.call.stop, work).await
        })
    }
}

fn file_name(file: &FileData) -> String {
    let name = file.name.clone().filter(|name| !name.is_empty());
    name.unwrap_or_else(|| {
        let ending = file.media_type.as_deref().and_then(extension_of);
        let ending = ending.map_or_else(String::new, |ending| format!(".{ending}"));
        format!("{}{ending}", Uuid::new_v4().simple())
    })
}

/// Reads what the service says about a file. Without an id there is no file.
fn read(file: Value, scope: Option<&str>) -> Option<FileInfo> {
    let id = file.name("id")?;
    // A container has paths and not names.
    let path = file.filled("path").and_then(|path| path.rsplit('/').next());
    let name = file.filled("filename").or(path).unwrap_or(&id);
    Some(FileInfo {
        name: Some(name.to_owned()),
        media_type: media_type_of(name).map(str::to_owned),
        size: file.field("bytes").and_then(Value::as_u64),
        created_at: file.field("created_at").and_then(|at| utc(at.as_f64()?)),
        purpose: file.name("purpose"),
        scope: scope.map(str::to_owned),
        raw: Raw::new(file),
        id,
        ..FileInfo::default()
    })
}
