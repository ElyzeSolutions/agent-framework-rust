//! The tools of several servers for the runs of an agent.

use std::collections::{BTreeSet, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Session, Tool, Turn, Values};
use futures_util::future::join_all;
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinHandle};

use crate::{McpError, McpServer};

/// Something that the program can show or count. The run goes on.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum McpReport {
    /// The run does not have the tools of this server.
    ServerFailed {
        /// The name of the server in this program.
        server: String,
        /// Why. An ended sign-in is [`McpError::SignInNeeded`] in its chain of causes.
        error: Error,
    },
    /// Another tool has this name already. This one is left out. A prefix helps.
    NameTaken {
        /// The name of the server in this program.
        server: String,
        /// The name of the tool.
        tool: String,
    },
}

/// So much work can go on for runs that wait no longer. Then the oldest one ends.
const MOST_LATE: usize = 100;

/// The work that connects servers. It can go on without its run.
#[derive(Default)]
struct Preparations(Mutex<Work>);

#[derive(Default)]
struct Work {
    /// Each work listens here for the end. A close puts a new one in its place, for the work after it.
    end: watch::Sender<()>,
    late: VecDeque<AbortHandle>,
}

impl Preparations {
    fn lock(&self) -> MutexGuard<'_, Work> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends all work that began, and waits until it is gone.
    async fn close(&self) {
        let work = std::mem::take(&mut *self.lock());
        work.end.send_replace(());
        work.end.closed().await;
    }
}

/// A run that waits for a server. The work goes on without it.
struct Waiting<'a> {
    task: JoinHandle<Result<Vec<Tool>>>,
    all: &'a Preparations,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if self.task.is_finished() {
            return;
        }
        let mut work = self.all.lock();
        work.late.retain(|task| !task.is_finished());
        work.late.push_back(self.task.abort_handle());
        if work.late.len() > MOST_LATE
            && let Some(oldest) = work.late.pop_front()
        {
            oldest.abort();
        }
    }
}

type Listen = Arc<dyn Fn(McpReport) + Send + Sync>;

#[derive(Clone)]
struct Member {
    server: McpServer,
    is_required: bool,
}

/// Gives the tools of several servers to an agent.
///
/// All servers connect at the same time. One that is down or slow does not stop the others.
#[derive(Clone)]
pub struct McpToolset {
    id: String,
    members: Vec<Member>,
    limit: Duration,
    rest: Duration,
    listen: Option<Listen>,
    /// All copies share it, so a close ends the work of all.
    preparations: Arc<Preparations>,
}

impl Default for McpToolset {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for McpToolset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let servers: Vec<_> = self.members.iter().map(|member| &member.server).collect();
        f.debug_struct("McpToolset")
            .field("id", &self.id)
            .field("servers", &servers)
            .finish_non_exhaustive()
    }
}

impl McpToolset {
    /// No servers. A run waits at most 10 seconds for a server, and a server that failed rests for 30 seconds.
    #[must_use]
    pub fn new() -> Self {
        Self {
            id: "mcp".to_owned(),
            members: Vec::new(),
            limit: Duration::from_secs(10),
            rest: Duration::from_secs(30),
            listen: None,
            preparations: Arc::default(),
        }
    }

    /// The id of the provider, for an agent with more than one toolset.
    #[must_use]
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Adds a server. A run goes on without it when it fails.
    #[must_use]
    pub fn server(mut self, server: McpServer) -> Self {
        self.members.push(Member {
            server,
            is_required: false,
        });
        self
    }

    /// Adds a server that each run needs. When it fails, the run fails.
    #[must_use]
    pub fn required_server(mut self, server: McpServer) -> Self {
        self.members.push(Member {
            server,
            is_required: true,
        });
        self
    }

    /// How long a run waits for a server that is not connected. The server goes on to connect, so the next run can have its tools.
    #[must_use]
    pub const fn wait_at_most(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self
    }

    /// How long a server that failed is not asked again for the same person. New headers of the person end it.
    #[must_use]
    pub const fn rest_after_failure(mut self, rest: Duration) -> Self {
        self.rest = rest;
        self
    }

    /// Tells the program what went wrong. Without it there is only a warning in the log.
    #[must_use]
    pub fn on_report(mut self, listen: impl Fn(McpReport) + Send + Sync + 'static) -> Self {
        self.listen = Some(Arc::new(listen));
        self
    }

    /// Ends the connections of all servers, and the work of runs that still connect.
    pub async fn close(&self) {
        // First the work: else it could open a connection after the end.
        self.preparations.close().await;
        join_all(self.members.iter().map(|member| member.server.close())).await;
    }

    /// The tools of all servers for a run of this person, in the order of the servers. `taken` are names that tools of the program
    /// have already.
    ///
    /// # Errors
    ///
    /// A required server failed.
    pub async fn tools(
        &self,
        values: &Values,
        session: Option<&Session>,
        taken: &[Tool],
    ) -> Result<Vec<Tool>> {
        let lists = self.members.iter();
        let lists = lists.map(|member| self.tools_of(&member.server, values, session));
        let lists = join_all(lists).await;
        let mut names: BTreeSet<String> = taken.iter().map(|tool| tool.name().to_owned()).collect();
        let mut all = Vec::new();
        for (member, list) in self.members.iter().zip(lists) {
            let server = member.server.name().to_owned();
            match list {
                Ok(tools) => {
                    for tool in tools {
                        if names.insert(tool.name().to_owned()) {
                            all.push(tool);
                        } else {
                            let tool = tool.name().to_owned();
                            let server = server.clone();
                            self.report(McpReport::NameTaken { server, tool });
                        }
                    }
                }
                Err(error) => {
                    let report = McpReport::ServerFailed {
                        server,
                        error: error.clone(),
                    };
                    self.report(report);
                    if member.is_required {
                        return Err(error);
                    }
                }
            }
        }
        Ok(all)
    }

    async fn tools_of(
        &self,
        server: &McpServer,
        values: &Values,
        session: Option<&Session>,
    ) -> Result<Vec<Tool>> {
        let rest = self.rest;
        let work = {
            let (server, values, session) = (server.clone(), values.clone(), session.cloned());
            let mut end = self.preparations.lock().end.subscribe();
            async move {
                tokio::select! {
                    tools = server.tools_or_rest(&values, session.as_ref(), rest) => tools,
                    // Without the toolset nobody can end the work, and the server can still be in use.
                    Ok(()) = end.changed() => {
                        let text = "The MCP toolset was closed.";
                        Err(McpError::Closed.into_error(ErrorKind::Tool, text))
                    }
                }
            }
        };
        // The work is a task of its own: a slow server finishes to connect also when this run does not wait for it.
        let mut waiting = Waiting {
            task: tokio::spawn(work),
            all: &self.preparations,
        };
        match tokio::time::timeout(self.limit, &mut waiting.task).await {
            Ok(Ok(tools)) => tools,
            Ok(Err(crash)) => {
                let text = "The MCP server could not be prepared.";
                Err(Error::new(ErrorKind::Tool, text).with_source(crash))
            }
            Err(_) => {
                let text = format!("The MCP server '{}' is not ready yet.", server.name());
                Err(McpError::TimedOut(self.limit).into_error(ErrorKind::Tool, text))
            }
        }
    }

    fn report(&self, report: McpReport) {
        match &report {
            McpReport::ServerFailed { server, error } => {
                let cause = error.downcast_ref().map_or("other", McpError::name);
                // Safe in a log: `cause` is the short name of an error.
                tracing::warn!(server, cause, "a run goes on without an MCP server");
            }
            McpReport::NameTaken { server, tool } => {
                tracing::warn!(
                    server,
                    tool,
                    "a tool of an MCP server has a name that is taken"
                );
            }
        }
        if let Some(listen) = &self.listen {
            listen(report);
        }
    }
}

impl ContextProvider for McpToolset {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let tools = self.tools(&turn.values, Some(&turn.session), &turn.tools);
            let tools = tools.await?;
            turn.tools.extend(tools);
            Ok(())
        })
    }
}
