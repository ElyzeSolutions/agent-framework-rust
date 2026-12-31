//! What a server can ask of this program, for one link.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{BoxFuture, Values};
use tokio::sync::watch;
use tokio::time::{Duration, Instant};

use super::Core;
use super::connection::Connection;
use super::pauses::Pauses;
use crate::elicitation::Elicitor;
use crate::link::{McpHost, Notice};
use crate::sampling::Sampler;
use crate::secrets::without_values;
use crate::{McpError, Refusal, RemoteKind};

/// This program, for one link.
pub(crate) struct Host {
    core: Weak<Core>,
    connection: Weak<Connection>,
    sampler: Sampler,
    elicitor: Elicitor,
    /// The ones of the connection.
    pub(crate) pauses: Arc<Pauses>,
    server: String,
    stage: watch::Sender<Stage>,
    lines: LineLimit,
}

/// What a server may still do over a link. Something of the link can live longer than its place in the connection, and it must not work on
/// the connection then.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Open,
    /// The program closed the link, and its open calls go on. What the server says about its lists does not count any more.
    Closing,
    /// The link is closed or replaced, or it did not open. The server gets no answer and no new headers.
    Over,
}

/// The host of a link that opens. Without [`Opening::done`] the host is over, also when nobody waits for the link any more.
pub(crate) struct Opening(Option<Arc<Host>>);

impl Opening {
    pub(crate) const fn new(host: Arc<Host>) -> Self {
        Self(Some(host))
    }

    pub(crate) fn done(mut self) {
        self.0 = None;
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        if let Some(host) = &self.0 {
            host.end();
        }
    }
}

/// The most lines of a server in the log of this program in one minute.
const MAX_LINES: u32 = 600;

/// Counts the lines of a server. A server can write without being asked, and it must not fill the log.
#[derive(Default)]
struct LineLimit(Mutex<Option<(Instant, u32)>>);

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
            let answer = self.while_open(self.sampler.answer(request)).await?;
            answer.map_err(|failure| failure.for_server())
        })
    }

    fn sample_for_call(&self, request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        let answer = self.sampler.answer(request);
        Box::pin(async { answer.await.map_err(|failure| failure.for_program()) })
    }

    fn elicit(&self, request: JsonMap) -> BoxFuture<'_, Result<JsonMap, McpError>> {
        Box::pin(async {
            // The older protocol does not say which call the question is for. A guess could show it to the wrong person.
            let answer = self.elicitor.answer(request, self.person(), None);
            let answer = self.while_open(answer).await?;
            answer.map_err(|failure| failure.for_server())
        })
    }

    fn renew_headers<'a>(&'a self, refusal: &'a Refusal) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let (Some(core), Some(connection)) = (self.core.upgrade(), self.connection.upgrade())
            else {
                return false;
            };
            let renewed = core.renew_headers(&connection, refusal);
            self.while_open(renewed).await.unwrap_or(false)
        })
    }

    fn notice(&self, notice: Notice) {
        let kind = match notice {
            Notice::ToolsChanged => RemoteKind::Tool,
            Notice::PromptsChanged => RemoteKind::Prompt,
            Notice::Log { level, data } => return self.log(&level, &data),
        };
        if self.has_ended() {
            return;
        }
        if let (Some(core), Some(connection)) = (self.core.upgrade(), self.connection.upgrade()) {
            let load = core.reload_later(&connection, kind);
            // The end can have come since the first look, and then it did not see this load.
            if let Some(load) = load.filter(|_| self.has_ended()) {
                load.abort();
            }
        }
    }
}

/// The most characters of one line of a server in the log of this program.
const MAX_LINE: usize = 2000;

impl Host {
    pub(crate) fn new(core: &Arc<Core>, connection: &Arc<Connection>) -> Self {
        let settings = &core.settings;
        Self {
            core: Arc::downgrade(core),
            connection: Arc::downgrade(connection),
            sampler: Sampler::new(&settings.name, settings.sampling.clone()),
            elicitor: Elicitor::new(&settings.name, settings.elicitation.clone()),
            pauses: Arc::clone(&connection.pauses),
            server: settings.name.clone(),
            stage: watch::Sender::new(Stage::Open),
            lines: LineLimit::default(),
        }
    }

    fn go_to(&self, next: Stage) {
        self.stage.send_if_modified(|stage| {
            let is_new = *stage < next;
            *stage = next.max(*stage);
            is_new
        });
    }

    /// From now on the lists of the server do not count.
    pub(crate) fn stop_notices(&self) {
        self.go_to(Stage::Closing);
    }

    /// From now on the server can do nothing over this link but write into the log.
    pub(crate) fn end(&self) {
        self.go_to(Stage::Over);
    }

    /// True when the lists of the server do not count any more.
    pub(crate) fn has_ended(&self) -> bool {
        *self.stage.borrow() >= Stage::Closing
    }

    /// Does work that the server asked for by itself, as long as its link is there. The clocks of the connection stand for it, so it must
    /// not go on for a server that is gone.
    async fn while_open<T>(&self, work: impl Future<Output = T>) -> Result<T, McpError> {
        let mut stage = self.stage.subscribe();
        tokio::select! {
            biased;
            _ = stage.wait_for(|stage| *stage == Stage::Over) => Err(McpError::Closed),
            result = async {
                let _pause = self.pauses.start();
                work.await
            } => Ok(result),
        }
    }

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
