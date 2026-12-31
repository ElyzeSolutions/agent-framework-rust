//! Loads the lists of tools and prompts.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_framework_core::telemetry::{Telemetry, features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;
use tracing::Instrument as _;

use super::Core;
use super::connection::{Connection, Open};
use super::open::failed;
use crate::link::{LinkFacts, McpRequest, in_time};
use crate::result::size_within;
use crate::trace::Subject;
use crate::{Approval, McpError, RemoteKind};

/// Why a load did not end.
enum Stop {
    /// Another link took the place. Pages of two links do not go together, so the load begins again.
    Replaced,
    /// The link is gone.
    Lost {
        operation: String,
        cause: Box<McpError>,
    },
    Failed(Error),
}

const fn noun(kind: RemoteKind) -> &'static str {
    match kind {
        RemoteKind::Tool => "tool",
        RemoteKind::Prompt => "prompt",
    }
}

const fn has(facts: &LinkFacts, kind: RemoteKind) -> bool {
    match kind {
        RemoteKind::Tool => facts.tools,
        RemoteKind::Prompt => facts.prompts,
    }
}

impl Core {
    const fn wants(&self, kind: RemoteKind) -> bool {
        match kind {
            RemoteKind::Tool => self.settings.load_tools,
            RemoteKind::Prompt => self.settings.load_prompts,
        }
    }

    /// Lists that load again are old until they are there. With a rule of the program for approvals nobody may use the old rule then, also
    /// when the load fails or nobody waits for it.
    pub(crate) fn distrust(&self, connection: &Connection, kinds: &[RemoteKind]) {
        if matches!(self.settings.approval, Approval::Decide(_)) {
            for kind in kinds.iter().filter(|kind| self.wants(**kind)) {
                connection.distrust(*kind);
            }
        }
    }

    /// Loads the lists that are not from the open link. When all are, no request goes out.
    pub(crate) async fn load_missing(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        kinds: &[RemoteKind],
    ) -> Result<()> {
        self.load(connection, kinds, false).await
    }

    /// Loads lists again.
    pub(crate) async fn reload(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        kinds: &[RemoteKind],
    ) -> Result<()> {
        self.load(connection, kinds, true).await
    }

    /// The definitions of the tools as the server gives them now. Nothing is kept or left out.
    pub(crate) async fn definitions(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
    ) -> Result<Vec<JsonMap>> {
        let open = self.open(connection).await?;
        let load = async {
            let tools = self.list(&open, RemoteKind::Tool).await;
            tools.map_err(|stop| match stop {
                Stop::Failed(error) => error,
                Stop::Lost { cause, .. } => {
                    let text = "Failed to load tools - connection lost.";
                    cause.into_error(ErrorKind::ToolExecution, text)
                }
                Stop::Replaced => failed("The connection changed while the tools loaded."),
            })
        };
        self.in_discovery_time(load).await
    }

    async fn load(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        kinds: &[RemoteKind],
        is_forced: bool,
    ) -> Result<()> {
        mark_feature_used(features::MCP);
        if is_forced {
            self.distrust(connection, kinds);
        }
        let closes = connection.closes();
        // The connection has a limit of its own. A process that starts slowly must not take the time of the lists.
        self.open(connection).await?;
        let load = self.load_linked(connection, kinds, is_forced, closes);
        self.in_discovery_time(load).await
    }

    /// Ends the work on a list of the server when it takes too long. Each page alone can be in time, and all of them together not.
    pub(crate) async fn in_discovery_time<T>(
        &self,
        work: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let Some(limit) = self.settings.discovery_timeout else {
            return work.await;
        };
        tokio::time::timeout(limit, work).await.unwrap_or_else(|_| {
            let cause = McpError::DiscoveryTimedOut(limit);
            let text = format!("Failed to load MCP discovery: {cause}");
            Err(self.explained(cause, ErrorKind::ToolExecution, text))
        })
    }

    async fn load_linked(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        kinds: &[RemoteKind],
        is_forced: bool,
        closes: u64,
    ) -> Result<()> {
        let _only_one = connection.loading.lock().await;
        let mut last_loss = None;
        for _ in 0..2 {
            let open = self.open(connection).await?;
            match self.load_once(connection, &open, kinds, is_forced).await {
                Ok(()) => return Ok(()),
                Err(Stop::Failed(error)) => return Err(error),
                Err(Stop::Replaced) => last_loss = None,
                Err(Stop::Lost { operation, cause }) => {
                    if last_loss.is_none() {
                        self.recover(connection, &open, closes, &operation, (*cause).clone())
                            .await?;
                    }
                    last_loss = Some((operation, cause));
                }
            }
        }
        let Some((operation, cause)) = last_loss else {
            return Err(failed(
                "Failed to load MCP discovery - connection changed again after restarting the catalog.",
            ));
        };
        let what = operation.strip_suffix(" discovery");
        let text = what.map_or_else(
            || format!("MCP connection lost during {operation}."),
            |what| format!("Failed to load {what}s - connection lost."),
        );
        Err(cause.into_error(ErrorKind::ToolExecution, text))
    }

    /// Loads all lists over one link, and stores them in one step.
    async fn load_once(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        open: &Arc<Open>,
        kinds: &[RemoteKind],
        is_forced: bool,
    ) -> Result<(), Stop> {
        let old = connection.catalog();
        let kinds = kinds.iter().copied().filter(|kind| self.wants(*kind));
        let kinds = kinds.filter(|kind| is_forced || !old.is_loaded(*kind, open.generation));
        let kinds: Vec<_> = kinds.collect();
        if kinds.is_empty() {
            return Ok(());
        }
        self.check_alive(open).await?;
        let mut catalog = (*old).clone();
        for kind in kinds {
            if has(open.link.facts(), kind) {
                let list = self.list(open, kind).await?;
                catalog = catalog
                    .with_list(
                        self,
                        kind,
                        list,
                        open.generation,
                        connection.principal.as_deref(),
                    )
                    .map_err(Stop::Failed)?;
            } else {
                // Safe in a log: `noun` gives a word of this crate.
                tracing::debug!(
                    server = self.settings.name,
                    "the MCP server has no {}s",
                    noun(kind)
                );
                catalog.set_loaded(kind, open.generation);
            }
        }
        let place = connection.open.lock().await;
        if place
            .as_ref()
            .is_some_and(|now| now.generation != open.generation)
        {
            return Err(Stop::Replaced);
        }
        catalog.publish();
        connection.set_catalog(catalog);
        if self.is_abandoned.load(Ordering::Acquire) {
            connection.set_catalog(super::catalog::Catalog::default());
        }
        Ok(())
    }

    /// Asks an old server whether it is still there. An old link can look open for a long time.
    async fn check_alive(&self, open: &Open) -> Result<(), Stop> {
        let is_new = open.is_new.swap(false, Ordering::AcqRel);
        if is_new || !open.link.facts().is_legacy || open.has_no_ping.load(Ordering::Acquire) {
            return Ok(());
        }
        let Err(cause) = in_time(
            self.settings.request_timeout,
            open.link.request(McpRequest::Ping),
        )
        .await
        else {
            return Ok(());
        };
        if cause.is_unknown_method() {
            open.has_no_ping.store(true, Ordering::Release);
            return Ok(());
        }
        if self.has_given_link && !cause.is_connection_loss() {
            let text = "MCP connection liveness check failed.";
            return Err(Stop::Failed(
                cause.into_error(ErrorKind::ToolExecution, text),
            ));
        }
        Err(Stop::Lost {
            operation: "connection liveness check".to_owned(),
            cause: Box::new(cause),
        })
    }

    /// All pages of one list.
    async fn list(&self, open: &Open, kind: RemoteKind) -> Result<Vec<JsonMap>, Stop> {
        let noun = noun(kind);
        let mut all = Vec::new();
        let mut cursor = None;
        let mut pages = 0;
        // Each answer has a limit, and all pages together have the same one. Else many large pages could fill the memory.
        let limit = self.settings.max_response_bytes.get();
        let mut bytes_left = limit;
        loop {
            let mut page = self.page(open, kind, cursor).await?;
            pages += 1;
            if let Some(Value::Array(items)) = page.remove(&format!("{noun}s")) {
                let Some(bytes) = size_within(&items, bytes_left) else {
                    let cause = McpError::TooLarge { limit };
                    let text = format!("Failed to load {noun}s: {cause}");
                    let error = cause.into_error(ErrorKind::ToolExecution, text);
                    return Err(Stop::Failed(error));
                };
                bytes_left -= bytes;
                all.extend(items.into_iter().filter_map(|item| match item {
                    Value::Object(item) => Some(item),
                    _ => None,
                }));
            }
            if let Some(limit) = self.settings.max_items
                && all.len() > limit
            {
                let text = format!(
                    "MCP {noun} discovery exceeded max_discovery_items={limit}; the server returned {} {noun}s. \
                     Increase max_discovery_items, or set it to None only for a trusted MCP server.",
                    all.len()
                );
                return Err(Stop::Failed(failed(text)));
            }
            // An empty text is also a next page.
            let Some(Value::String(next)) = page.remove("nextCursor") else {
                return Ok(all);
            };
            if let Some(limit) = self.settings.max_pages
                && pages >= limit
            {
                let text = format!(
                    "MCP {noun} discovery exceeded max_discovery_pages={limit}; the server returned a continuation \
                     cursor after page {pages}. Increase max_discovery_pages, or set it to None only for a trusted MCP \
                     server."
                );
                return Err(Stop::Failed(failed(text)));
            }
            cursor = Some(next);
        }
    }

    async fn page(
        &self,
        open: &Open,
        kind: RemoteKind,
        cursor: Option<String>,
    ) -> Result<JsonMap, Stop> {
        let (method, request) = match kind {
            RemoteKind::Tool => ("tools/list", McpRequest::ListTools { cursor }),
            RemoteKind::Prompt => ("prompts/list", McpRequest::ListPrompts { cursor }),
        };
        let span = self.trace.span(method, Subject::Nothing);
        let send = in_time(self.settings.request_timeout, open.link.request(request));
        send.instrument(span.clone()).await.map_err(|cause| {
            // All runs share the lists, so the switch of the process counts.
            let telemetry = Telemetry::process();
            self.trace
                .fail(telemetry, &span, cause.name(), &cause.to_string());
            let noun = noun(kind);
            if cause.is_connection_loss() {
                let operation = format!("{noun} discovery");
                let cause = Box::new(cause);
                return Stop::Lost { operation, cause };
            }
            let text = format!("Failed to load {noun}s: {cause}");
            Stop::Failed(self.explained(cause, ErrorKind::ToolExecution, text))
        })
    }
}
