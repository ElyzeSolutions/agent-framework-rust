//! One request about files. The names are the ones of .NET: the conventions have none for files.

use std::sync::Arc;
use std::time::Instant;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::metrics::FILES_DURATION;
use agent_framework_core::telemetry::{Amount, MetricAttributes, Telemetry, error_name, names};
use agent_framework_core::types::{Error, Result};
use agent_framework_media::files::{FileClient, FileDownload, FileInfo, FileList, FileOptions};
use agent_framework_media::{FileData, ServiceInfo};
use futures_util::{StreamExt as _, stream};
use tracing::field::Empty;
use tracing::{Instrument as _, Span};

use super::names::{
    FILE_NAME, FILE_SIZE, FILES_COUNT, FILES_ID, FILES_MEDIA_TYPE, FILES_OPERATION, FILES_PROVIDER,
    REQUEST_OPTIONS,
};
use super::{ObservedMedia, open_options};
use crate::operation::{fault, place, seconds_since};

impl FileClient for ObservedMedia<dyn FileClient> {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn upload(&self, file: FileData, options: FileOptions) -> BoxFuture<'_, Result<FileInfo>> {
        let telemetry = Telemetry::of(&options.call.values);
        if !telemetry.is_on() {
            return self.0.upload(file, options);
        }
        let telemetry = telemetry.clone();
        Box::pin(async move {
            let call = FileCall::start(&telemetry, "files.upload", self.info(), &options);
            let span = &call.span;
            if let Some(media_type) = &file.media_type {
                span.record(FILES_MEDIA_TYPE, media_type);
            }
            span.record(FILE_SIZE, i64::try_from(file.bytes.len()).ok());
            call.name(file.name.as_deref());
            let work = span.in_scope(|| self.0.upload(file, options));
            let answer = work.instrument(span.clone()).await;
            if let Ok(info) = &answer {
                span.record(FILES_ID, &info.id);
            }
            call.end(answer)
        })
    }

    fn download<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<FileDownload>> {
        let telemetry = Telemetry::of(&options.call.values);
        if !telemetry.is_on() {
            return self.0.download(id, options);
        }
        let telemetry = telemetry.clone();
        Box::pin(async move {
            let call = FileCall::start(&telemetry, "files.download", self.info(), &options);
            call.span.record(FILES_ID, id);
            let work = call.span.in_scope(|| self.0.download(id, options));
            let answer = work.instrument(call.span.clone()).await;
            if let Ok(file) = &answer {
                if let Some(media_type) = &file.media_type {
                    call.span.record(FILES_MEDIA_TYPE, media_type);
                }
                call.name(file.name.as_deref());
            }
            call.end(answer)
        })
    }

    fn find<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<Option<FileInfo>>> {
        let telemetry = Telemetry::of(&options.call.values);
        if !telemetry.is_on() {
            return self.0.find(id, options);
        }
        let telemetry = telemetry.clone();
        Box::pin(async move {
            let call = FileCall::start(&telemetry, "files.get_info", self.info(), &options);
            call.span.record(FILES_ID, id);
            let work = call.span.in_scope(|| self.0.find(id, options));
            let answer = work.instrument(call.span.clone()).await;
            if let Ok(Some(info)) = &answer {
                call.found(info);
            }
            call.end(answer)
        })
    }

    fn list(&self, options: FileOptions) -> FileList {
        let telemetry = Telemetry::of(&options.call.values);
        if !telemetry.is_on() {
            return self.0.list(options);
        }
        let telemetry = telemetry.clone();
        let next = Arc::clone(&self.0);
        // The span starts at the first read, as the request does.
        let list = async move {
            let call = FileCall::start(&telemetry, "files.list", next.info(), &options);
            let files = call.span.in_scope(|| next.list(options));
            stream::unfold(
                Listing {
                    files,
                    count: 0,
                    call,
                },
                |mut list| async move {
                    let span = list.call.span.clone();
                    let file = list.files.next().instrument(span).await?;
                    match &file {
                        Ok(_) => list.count = list.count.saturating_add(1),
                        Err(error) => list.call.failed(error),
                    }
                    Some((file, list))
                },
            )
        };
        stream::once(list).flatten().boxed()
    }

    fn delete<'a>(&'a self, id: &'a str, options: FileOptions) -> BoxFuture<'a, Result<bool>> {
        let telemetry = Telemetry::of(&options.call.values);
        if !telemetry.is_on() {
            return self.0.delete(id, options);
        }
        let telemetry = telemetry.clone();
        Box::pin(async move {
            let call = FileCall::start(&telemetry, "files.delete", self.info(), &options);
            call.span.record(FILES_ID, id);
            let work = call.span.in_scope(|| self.0.delete(id, options));
            let answer = work.instrument(call.span.clone()).await;
            call.end(answer)
        })
    }
}

/// A list whose files still come.
struct Listing {
    // The files come first: their request ends before the span.
    files: FileList,
    count: u64,
    call: FileCall,
}

impl Drop for Listing {
    fn drop(&mut self) {
        self.call
            .span
            .record(FILES_COUNT, i64::try_from(self.count).ok());
    }
}

/// Tells about one request. The drop measures the time, so it is measured one time on every way out.
struct FileCall {
    span: Span,
    telemetry: Telemetry,
    start: Instant,
    /// What a measurement may tell. An id or a name would make a new line of measurements for each file.
    attributes: MetricAttributes,
}

impl FileCall {
    fn start(
        telemetry: &Telemetry,
        name: &'static str,
        info: &ServiceInfo,
        options: &FileOptions,
    ) -> Self {
        let (host, port) = place(info.url.as_deref());
        let provider = info.provider.as_deref();
        // Safe in a span: `purpose` and `scope` are words of the service.
        let span = tracing::info_span!(
            "files.request",
            otel.name = name,
            otel.kind = "client",
            otel.status_code = Empty,
            otel.status_description = Empty,
            files.operation.name = name,
            files.provider.name = provider,
            files.id = Empty,
            files.purpose = options.purpose,
            files.scope = options.scope,
            files.media_type = Empty,
            files.list.count = Empty,
            file.name = Empty,
            file.size = Empty,
            agent_framework.request.additional_properties = Empty,
            server.address = host,
            server.port = port.map(i64::from),
            error.type = Empty,
        );
        if telemetry.shows_content()
            && let Some(options) = open_options(&options.extra)
        {
            // Safe in a span: `options` is here only when the switch for private data is on.
            span.record(REQUEST_OPTIONS, options);
        }
        let mut attributes: MetricAttributes = vec![(FILES_OPERATION, name.into())];
        attributes.extend(provider.map(|provider| (FILES_PROVIDER, provider.into())));
        attributes.extend(host.map(|host| (names::SERVER_ADDRESS, host.into())));
        attributes.extend(port.map(|port| (names::SERVER_PORT, port.into())));
        Self {
            span,
            telemetry: telemetry.clone(),
            start: Instant::now(),
            attributes,
        }
    }

    /// The name of a file is private.
    fn name(&self, name: Option<&str>) {
        if let Some(name) = name.filter(|_| self.telemetry.shows_content()) {
            self.span.record(FILE_NAME, name);
        }
    }

    fn found(&self, info: &FileInfo) {
        if let Some(size) = info.size {
            self.span.record(FILE_SIZE, i64::try_from(size).ok());
        }
        if let Some(media_type) = &info.media_type {
            self.span.record(FILES_MEDIA_TYPE, media_type);
        }
        self.name(info.name.as_deref());
    }

    fn end<T>(mut self, answer: Result<T>) -> Result<T> {
        if let Err(error) = &answer {
            self.failed(error);
        }
        answer
    }

    fn failed(&mut self, error: &Error) {
        if let Some(error) = fault(error) {
            let name = error_name(error);
            self.telemetry.fail(&self.span, &name, &error.to_string());
            self.attributes.push((names::ERROR_TYPE, name.into()));
        }
    }
}

impl Drop for FileCall {
    fn drop(&mut self) {
        let sink = self.telemetry.sink();
        if sink.is_measuring() {
            let seconds = Amount::Seconds(seconds_since(self.start));
            self.span
                .in_scope(|| sink.measure(&FILES_DURATION, seconds, &self.attributes));
        }
    }
}
