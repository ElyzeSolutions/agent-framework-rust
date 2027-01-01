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
use super::pauses::{Pauses, TooLate};
use crate::link::{LinkFacts, McpRequest};
use crate::result::size_within;
use crate::trace::Subject;
use crate::{ApprovalRule, McpError, RemoteKind};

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

/// A list of a server.
#[derive(Clone, Copy)]
pub(crate) enum List {
    Tools,
    Prompts,
    Resources,
    /// The templates for addresses of resources.
    Templates,
}

impl From<RemoteKind> for List {
    fn from(kind: RemoteKind) -> Self {
        match kind {
            RemoteKind::Tool => Self::Tools,
            RemoteKind::Prompt => Self::Prompts,
        }
    }
}

impl List {
    /// One thing of the list, for messages.
    const fn noun(self) -> &'static str {
        match self {
            Self::Tools => "tool",
            Self::Prompts => "prompt",
            Self::Resources => "resource",
            Self::Templates => "resource template",
        }
    }

    /// The field with the list.
    const fn field(self) -> &'static str {
        match self {
            Self::Tools => "tools",
            Self::Prompts => "prompts",
            Self::Resources => "resources",
            Self::Templates => "resourceTemplates",
        }
    }

    const fn page(self, cursor: Option<String>) -> McpRequest {
        match self {
            Self::Tools => McpRequest::ListTools { cursor },
            Self::Prompts => McpRequest::ListPrompts { cursor },
            Self::Resources => McpRequest::ListResources { cursor },
            Self::Templates => McpRequest::ListResourceTemplates { cursor },
        }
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
        if matches!(self.settings.approval, ApprovalRule::Decide(_)) {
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

    /// The things of a list as the server gives them now. Nothing is kept or left out.
    pub(crate) async fn definitions(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        list: List,
    ) -> Result<Vec<JsonMap>> {
        let open = self.open(connection).await?;
        let noun = list.noun();
        let load = async {
            let all = self.list(&open, list).await;
            all.map_err(|stop| match stop {
                Stop::Failed(error) => error,
                Stop::Lost { cause, .. } => {
                    let text = format!("Failed to load {noun}s - connection lost.");
                    cause.into_error(ErrorKind::ToolExecution, text)
                }
                Stop::Replaced => {
                    failed(format!("The connection changed while the {noun}s loaded."))
                }
            })
        };
        self.in_discovery_time(&connection.pauses, load).await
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
        // In a box, so that the future of the program stays small.
        let load = Box::pin(self.load_linked(connection, kinds, is_forced, closes));
        self.in_discovery_time(&connection.pauses, load).await
    }

    /// Ends the work on a list of the server when it takes too long. Each page alone can be in time, and all of them together not.
    pub(crate) async fn in_discovery_time<T>(
        &self,
        pauses: &Pauses,
        work: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let limit = self.settings.discovery_timeout;
        let work = pauses.within(limit, work).await;
        work.unwrap_or_else(|TooLate(limit)| {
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
        let mut lists = Vec::with_capacity(kinds.len());
        for kind in kinds {
            let list = if has(open.link.facts(), kind) {
                Some(self.list(open, kind.into()).await?)
            } else {
                None
            };
            lists.push((kind, list));
        }
        // A name can go from one list to the other, so what is gone from a list goes away before the first new list comes.
        let mut catalog = (*old).clone();
        for (kind, list) in &lists {
            catalog.forget_missing(*kind, list.as_deref().unwrap_or_default());
        }
        for (kind, list) in lists {
            if let Some(list) = list {
                catalog = catalog
                    .with_list(
                        &old,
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
                    List::from(kind).noun()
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
        let limit = self.settings.request_timeout;
        let ping = open.link.request(McpRequest::Ping);
        let Err(cause) = open.host.pauses.in_time(limit, ping).await else {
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
    async fn list(&self, open: &Open, list: List) -> Result<Vec<JsonMap>, Stop> {
        let noun = list.noun();
        let mut all = Vec::new();
        let mut cursor = None;
        let mut pages = 0;
        // Each answer has a limit, and all pages together have the same one. Else many large pages could fill the memory.
        let limit = self.settings.max_response_bytes.get();
        let mut bytes_left = limit;
        loop {
            let mut page = self.page(open, list, cursor).await?;
            pages += 1;
            if let Some(Value::Array(items)) = page.remove(list.field()) {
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

    async fn page(&self, open: &Open, list: List, cursor: Option<String>) -> Result<JsonMap, Stop> {
        let request = list.page(cursor);
        let span = self.trace.span(request.method(), Subject::Nothing);
        let limit = self.settings.request_timeout;
        let send = open.host.pauses.in_time(limit, open.link.request(request));
        send.instrument(span.clone()).await.map_err(|cause| {
            // All runs share the lists, so the switch of the process counts.
            let telemetry = Telemetry::process();
            self.trace
                .fail(telemetry, &span, cause.name(), &cause.to_string());
            let noun = list.noun();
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
