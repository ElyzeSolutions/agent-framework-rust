//! The connection of one person to one server.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, JsonMap};
use tokio::task::JoinHandle;
use tokio::time::{Duration, Instant};

use super::Core;
use super::catalog::Catalog;
use crate::link::{McpHost, McpLink, Notice, SharedHeaders};
use crate::sampling::Sampler;
use crate::{McpError, RemoteKind};

/// One open link with its number. A new link has a larger number.
pub(crate) struct Open {
    pub(crate) link: Arc<dyn McpLink>,
    pub(crate) host: Arc<Host>,
    pub(crate) generation: u64,
    /// The server does not know `ping`.
    pub(crate) has_no_ping: AtomicBool,
    /// Nobody used the link yet, so a `ping` would be a waste.
    pub(crate) is_new: AtomicBool,
    /// Each call holds it for reading. So an end in order waits for the calls that are open.
    pub(crate) in_use: tokio::sync::RwLock<()>,
}

pub(crate) struct Connection {
    pub(crate) headers: SharedHeaders,
    /// The lock is held while a link opens. So several calls open only one.
    pub(crate) open: tokio::sync::Mutex<Option<Arc<Open>>>,
    /// The lock is held while the lists load.
    pub(crate) loading: tokio::sync::Mutex<()>,
    /// Grows with each close by the program. Work that started before must not open a new link.
    closes: AtomicU64,
    catalog: Mutex<Arc<Catalog>>,
    work: Mutex<Work>,
    /// The server failed for this person. Until this time a run does not ask it again.
    rest: Mutex<Option<(Instant, Error)>>,
}

/// Work in the background.
#[derive(Default)]
struct Work {
    watch: Option<JoinHandle<()>>,
    tools: Option<JoinHandle<()>>,
    prompts: Option<JoinHandle<()>>,
}

impl Connection {
    pub(crate) fn new(headers: SharedHeaders) -> Self {
        Self {
            headers,
            open: tokio::sync::Mutex::new(None),
            loading: tokio::sync::Mutex::new(()),
            closes: AtomicU64::new(0),
            catalog: Mutex::default(),
            work: Mutex::default(),
            rest: Mutex::new(None),
        }
    }

    pub(crate) fn catalog(&self) -> Arc<Catalog> {
        Arc::clone(&self.catalog.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn set_catalog(&self, catalog: Catalog) {
        *self.catalog.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(catalog);
    }

    fn work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn set_watch(&self, watch: JoinHandle<()>) {
        if let Some(old) = self.work().watch.replace(watch) {
            old.abort();
        }
    }

    /// Keeps the newest load of a list and stops the one before: its answer would be old.
    pub(crate) fn set_load(&self, kind: RemoteKind, load: JoinHandle<()>) {
        let mut work = self.work();
        let place = match kind {
            RemoteKind::Tool => &mut work.tools,
            RemoteKind::Prompt => &mut work.prompts,
        };
        if let Some(old) = place.replace(load) {
            old.abort();
        }
    }

    pub(crate) fn rest(&self, time: Duration, error: Error) {
        let until = Instant::now() + time;
        *self.rest.lock().unwrap_or_else(PoisonError::into_inner) = Some((until, error));
    }

    /// The failure of before, when the server still rests.
    pub(crate) fn rest_error(&self) -> Option<Error> {
        let mut rest = self.rest.lock().unwrap_or_else(PoisonError::into_inner);
        if rest
            .as_ref()
            .is_some_and(|(until, _)| *until <= Instant::now())
        {
            *rest = None;
        }
        rest.as_ref().map(|(_, error)| error.clone())
    }

    /// Takes the headers of the person. New ones can work where the old ones failed.
    pub(crate) fn set_headers(&self, headers: http::HeaderMap) {
        if self.headers.get() != headers {
            *self.rest.lock().unwrap_or_else(PoisonError::into_inner) = None;
            self.headers.set(headers);
        }
    }

    /// True while a list loads in the background.
    pub(crate) fn is_loading(&self, kind: RemoteKind) -> bool {
        let work = self.work();
        let load = match kind {
            RemoteKind::Tool => &work.tools,
            RemoteKind::Prompt => &work.prompts,
        };
        load.as_ref().is_some_and(|load| !load.is_finished())
    }

    /// How many times the program closed this connection.
    pub(crate) fn closes(&self) -> u64 {
        self.closes.load(Ordering::Acquire)
    }

    /// True when a link is open now.
    pub(crate) fn is_open(&self) -> bool {
        let open = self.open.try_lock();
        open.is_ok_and(|open| open.as_ref().is_some_and(|open| !open.link.is_closed()))
    }

    /// Stops all work in the background.
    pub(crate) fn stop_work(&self) {
        let work = std::mem::take(&mut *self.work());
        for task in [work.watch, work.tools, work.prompts].into_iter().flatten() {
            task.abort();
        }
    }

    /// Ends the link after its open calls. The lists stay, so a program can still show them.
    pub(crate) async fn close(&self) {
        self.closes.fetch_add(1, Ordering::AcqRel);
        self.stop_work();
        let open = self.open.lock().await.take();
        if let Some(open) = open {
            let _no_call = open.in_use.write().await;
            open.link.close().await;
        }
        // The server can have told something while the link closed.
        self.stop_work();
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stop_work();
    }
}

/// This program, for one link.
pub(crate) struct Host {
    pub(crate) core: Weak<Core>,
    pub(crate) connection: Weak<Connection>,
    pub(crate) sampler: Sampler,
    pub(crate) server: String,
}

impl McpHost for Host {
    fn sample(&self, request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(self.sampler.answer(request))
    }

    fn notice(&self, notice: Notice) {
        let kind = match notice {
            Notice::ToolsChanged => RemoteKind::Tool,
            Notice::PromptsChanged => RemoteKind::Prompt,
            Notice::Log { level, data } => return self.log(&level, &data),
        };
        if let (Some(core), Some(connection)) = (self.core.upgrade(), self.connection.upgrade()) {
            core.reload_later(&connection, kind);
        }
    }
}

/// The most characters of one line of a server in the log of this program.
const MAX_LINE: usize = 2000;

impl Host {
    /// Writes a line of the server into the log of this program. The server can repeat what it got, so the values of the headers are
    /// taken out.
    fn log(&self, level: &str, data: &serde_json::Value) {
        let text = data
            .as_str()
            .map_or_else(|| data.to_string(), str::to_owned);
        let headers = self.connection.upgrade();
        let headers = headers.map(|connection| connection.headers.get());
        let text = headers.map_or_else(|| text.clone(), |headers| without_values(&text, &headers));
        let text: String = text.chars().take(MAX_LINE).collect();
        let server = self.server.as_str();
        match level {
            "debug" => tracing::debug!(server, "{text}"),
            "info" | "notice" => tracing::info!(server, "{text}"),
            "warning" => tracing::warn!(server, "{text}"),
            _ => tracing::error!(server, "{text}"),
        }
    }
}

/// The text with a mark in place of each value of a header, and of the token after `Bearer`.
fn without_values(text: &str, headers: &http::HeaderMap) -> String {
    let values = headers.values().filter_map(|value| value.to_str().ok());
    let parts = values.map(|value| value.rsplit(' ').next().unwrap_or(value));
    // A short value, for example `1`, is no secret, and to take it out would spoil the text.
    let secrets = parts.filter(|part| part.len() >= 6);
    secrets.fold(text.to_owned(), |text, secret| text.replace(secret, "***"))
}
