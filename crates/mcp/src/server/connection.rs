//! The connection of one person to one server.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use agent_framework_core::types::{Error, JsonMap};
use agent_framework_core::{BoxFuture, Values};
use futures_util::future::join_all;
use tokio::task::JoinHandle;
use tokio::time::{Duration, Instant};

use super::Core;
use super::catalog::Catalog;
use super::pauses::Pauses;
use crate::elicitation::Elicitor;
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
    /// The person of the connection, when the credentials name one.
    pub(crate) principal: Option<String>,
    pub(crate) headers: SharedHeaders,
    /// The lock is held while a link opens. So several calls open only one.
    pub(crate) open: tokio::sync::Mutex<Option<Arc<Open>>>,
    /// Links that the program closed and that still wait for their calls.
    closing: Mutex<Vec<Arc<Open>>>,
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
    pub(crate) fn new(principal: Option<String>, headers: SharedHeaders) -> Self {
        Self {
            principal,
            headers,
            open: tokio::sync::Mutex::new(None),
            closing: Mutex::default(),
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

    /// Says that a list can be old. The next use loads it again.
    pub(crate) fn distrust(&self, kind: RemoteKind) {
        let mut catalog = self.catalog.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::make_mut(&mut catalog).set_generation(kind, None);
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

    fn closing(&self) -> MutexGuard<'_, Vec<Arc<Open>>> {
        self.closing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends the link after its open calls. The lists stay, so a program can still show them.
    ///
    /// The work has a task of its own. So the link also closes when nobody waits for this any more, and a second call waits for it.
    pub(crate) async fn close(self: &Arc<Self>) {
        self.closes.fetch_add(1, Ordering::AcqRel);
        self.stop_work();
        let connection = Arc::clone(self);
        // It ends without a value only when the runtime stops, and then the link is gone too.
        let _ = tokio::spawn(async move { connection.close_links().await }).await;
    }

    async fn close_links(&self) {
        let links = {
            let mut place = self.open.lock().await;
            let mut closing = self.closing();
            if let Some(open) = place.take() {
                open.host.is_over.store(true, Ordering::Release);
                closing.push(open);
            }
            // The server can have told something since the first stop. From now on nobody listens to this link, and the work of a link
            // that somebody opens later goes on.
            self.stop_work();
            closing.clone()
        };
        join_all(links.iter().map(|open| self.close_link(open))).await;
    }

    async fn close_link(&self, open: &Arc<Open>) {
        let _no_call = open.in_use.write().await;
        let is_same = |other: &Arc<Open>| Arc::ptr_eq(other, open);
        // Another close can have done it while this one waited.
        let is_waiting = self.closing().iter().any(is_same);
        if is_waiting {
            open.link.close().await;
            self.closing().retain(|other| !is_same(other));
        }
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
    pub(crate) elicitor: Elicitor,
    pub(crate) pauses: Pauses,
    pub(crate) server: String,
    /// The program closed the link. What the server says about its lists does not count any more.
    pub(crate) is_over: AtomicBool,
    pub(crate) lines: LineLimit,
}

/// The most lines of a server in the log of this program in one minute.
const MAX_LINES: u32 = 600;

/// Counts the lines of a server. A server can write without being asked, and it must not fill the log.
#[derive(Default)]
pub(crate) struct LineLimit(Mutex<Option<(Instant, u32)>>);

impl LineLimit {
    /// The number of this line in its minute, from 1.
    fn next(&self) -> u32 {
        let now = Instant::now();
        let mut minute = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (start, count) = minute
            .filter(|(start, _)| now.duration_since(*start) < Duration::from_mins(1))
            .unwrap_or((now, 0));
        let count = count.saturating_add(1);
        *minute = Some((start, count));
        count
    }
}

impl McpHost for Host {
    fn sample(&self, request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(async {
            let _pause = self.pauses.start();
            let answer = self.sampler.answer(request).await;
            answer.map_err(|failure| failure.for_server())
        })
    }

    fn sample_for_call(&self, request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        let answer = self.sampler.answer(request);
        Box::pin(async { answer.await.map_err(|failure| failure.for_program()) })
    }

    fn elicit(&self, request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(async {
            let _pause = self.pauses.start();
            // The older protocol does not say which call the question is for. A guess could show it to the wrong person.
            let answer = self.elicitor.answer(request, self.person(), None).await;
            answer.map_err(|failure| failure.for_server())
        })
    }

    fn notice(&self, notice: Notice) {
        let kind = match notice {
            Notice::ToolsChanged => RemoteKind::Tool,
            Notice::PromptsChanged => RemoteKind::Prompt,
            Notice::Log { level, data } => return self.log(&level, &data),
        };
        if self.is_over.load(Ordering::Acquire) {
            return;
        }
        if let (Some(core), Some(connection)) = (self.core.upgrade(), self.connection.upgrade()) {
            core.reload_later(&connection, kind);
        }
    }
}

/// The most characters of one line of a server in the log of this program.
const MAX_LINE: usize = 2000;

impl Host {
    /// Brings a question to the person that the server asks in place of the result of a call. The error is for the program.
    pub(crate) async fn elicit_for_call(
        &self,
        request: JsonMap,
        values: &Values,
    ) -> Result<JsonMap, McpError> {
        let values = Some(values.clone());
        let answer = self.elicitor.answer(request, self.person(), values).await;
        answer.map_err(|failure| failure.for_program())
    }

    /// The person of the connection, when the credentials name one.
    fn person(&self) -> Option<String> {
        self.connection.upgrade()?.principal.clone()
    }

    /// Writes a line of the server into the log of this program. The server can repeat what it got, so the values of the headers are
    /// taken out.
    fn log(&self, level: &str, data: &serde_json::Value) {
        let count = self.lines.next();
        if count > MAX_LINES {
            if count == MAX_LINES + 1 {
                let server = self.server.as_str();
                tracing::warn!(
                    server,
                    "an MCP server writes too many lines, the next ones of this minute are left out"
                );
            }
            return;
        }
        let text = data
            .as_str()
            .map_or_else(|| data.to_string(), str::to_owned);
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let trace = &core.trace;
        let headers = self.connection.upgrade();
        let headers = headers.map(|connection| connection.headers.get());
        let text = headers.map_or_else(|| text.clone(), |headers| without_values(&text, &headers));
        let text: String = text.chars().take(MAX_LINE).collect();
        let server = self.server.as_str();
        match level {
            "debug" => tracing::debug!(server, "{}", trace.log_private(&text)),
            "info" | "notice" => tracing::info!(server, "{}", trace.log_private(&text)),
            "warning" => tracing::warn!(server, "{}", trace.log_private(&text)),
            _ => tracing::error!(server, "{}", trace.log_private(&text)),
        }
    }
}

/// The text with a mark in place of each part of a header, for example of the token after `Bearer` and of each value of a cookie.
fn without_values(text: &str, headers: &http::HeaderMap) -> String {
    let values = headers.values().filter_map(|value| value.to_str().ok());
    let words = values.flat_map(|value| value.split([' ', '\t', ';', ',', '"']));
    let parts = words.flat_map(|word| {
        let value = word.split_once('=').map(|(_, value)| value);
        [Some(word), value].into_iter().flatten()
    });
    // A short value, for example `1`, is no secret, and to take it out would spoil the text. The same is true for the name of a scheme.
    let is_secret = |part: &&str| part.len() >= 6 && !part.eq_ignore_ascii_case("bearer");
    let mut secrets: Vec<&str> = parts.filter(is_secret).collect();
    // A long one can have a short one in it, and must not stay as a rest.
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    let secrets = secrets.into_iter();
    secrets.fold(text.to_owned(), |text, secret| text.replace(secret, "***"))
}
