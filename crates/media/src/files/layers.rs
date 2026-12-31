//! The layers around a client for files.

use std::sync::Arc;
use std::task::{Context, Poll};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use futures_util::stream::{self, StreamExt};
use tracing::{debug, warn};

use super::{FileClient, FileDownload, FileInfo, FileList, FileOptions};
use crate::private::trace_private;
use crate::{FileData, Layers, ServiceInfo};

type Next = Arc<dyn FileClient>;

impl Layers<dyn FileClient> {
    /// Starts with the client that does the work.
    pub fn new(client: impl FileClient + 'static) -> Self {
        Self::around(Arc::new(client))
    }

    /// Changes the options of each request, for example to set a scope.
    pub fn configure(self, change: impl Fn(&mut FileOptions) + Send + Sync + 'static) -> Self {
        self.layer(move |next| Arc::new(Configured { next, change }))
    }

    /// Writes each request to the log: `debug` without the names of files and without the options, `trace`
    /// with them when the program also allows private data in its [`Telemetry`](agent_framework_core::telemetry::Telemetry).
    pub fn logged(self) -> Self {
        self.layer(|next| Arc::new(Logged(next)))
    }
}

struct Configured<F> {
    next: Next,
    change: F,
}

impl<F: Fn(&mut FileOptions)> Configured<F> {
    fn changed(&self, mut options: FileOptions) -> FileOptions {
        (self.change)(&mut options);
        options
    }
}

impl<F: Fn(&mut FileOptions) + Send + Sync> FileClient for Configured<F> {
    fn info(&self) -> &ServiceInfo {
        self.next.info()
    }

    fn upload(&self, file: FileData, options: FileOptions) -> BoxFuture<'_, Result<FileInfo>> {
        self.next.upload(file, self.changed(options))
    }

    fn download<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<FileDownload>> {
        self.next.download(id, self.changed(options))
    }

    fn find<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<Option<FileInfo>>> {
        self.next.find(id, self.changed(options))
    }

    fn list(&self, options: FileOptions) -> FileList {
        self.next.list(self.changed(options))
    }

    fn delete<'a>(&'a self, id: &'a str, options: FileOptions) -> BoxFuture<'a, Result<bool>> {
        self.next.delete(id, self.changed(options))
    }
}

struct Logged(Next);

/// Writes the start and the end of one request.
async fn logged<T>(
    operation: &'static str,
    options: &FileOptions,
    run: BoxFuture<'_, Result<T>>,
) -> Result<T> {
    debug!(operation, "The file request starts.");
    trace_private!(operation, ?options, "The options of the file request.");
    let answer = run.await;
    match &answer {
        Ok(_) => debug!(operation, "The file request is done."),
        Err(error) => warn!(operation, kind = ?error.kind(), "The file request failed."),
    }
    answer
}

impl FileClient for Logged {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn upload(&self, file: FileData, options: FileOptions) -> BoxFuture<'_, Result<FileInfo>> {
        Box::pin(async move {
            trace_private!(
                name = file.name,
                bytes = file.bytes.len(),
                "The file to upload."
            );
            let shown = options.clone();
            logged("upload", &shown, self.0.upload(file, options)).await
        })
    }

    fn download<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<FileDownload>> {
        Box::pin(async move {
            let shown = options.clone();
            logged("download", &shown, self.0.download(id, options)).await
        })
    }

    fn find<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<Option<FileInfo>>> {
        Box::pin(async move {
            let shown = options.clone();
            logged("find", &shown, self.0.find(id, options)).await
        })
    }

    fn list(&self, options: FileOptions) -> FileList {
        debug!(operation = "list", "The file request starts.");
        trace_private!(
            operation = "list",
            ?options,
            "The options of the file request."
        );
        let mut files = self.0.list(options);
        let mut is_over = false;
        // A list that a reader leaves early has no line about its end.
        let read = move |context: &mut Context<'_>| {
            let next = files.poll_next_unpin(context);
            match &next {
                Poll::Ready(Some(Ok(file))) => {
                    trace_private!(name = file.name, "A file of the list.");
                }
                Poll::Ready(Some(Err(error))) => {
                    is_over = true;
                    warn!(operation = "list", kind = ?error.kind(), "The file request failed.");
                }
                Poll::Ready(None) if !is_over => {
                    is_over = true;
                    debug!(operation = "list", "The file request is done.");
                }
                Poll::Ready(None) | Poll::Pending => {}
            }
            next
        };
        stream::poll_fn(read).boxed()
    }

    fn delete<'a>(&'a self, id: &'a str, options: FileOptions) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let shown = options.clone();
            logged("delete", &shown, self.0.delete(id, options)).await
        })
    }
}
