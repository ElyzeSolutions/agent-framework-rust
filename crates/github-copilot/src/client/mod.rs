//! The connection to the GitHub Copilot program.
//!
//! All runs of an agent share one program. It starts before the first run, and it ends with the agent. When it ends before that, the
//! next run starts a new one: the conversations are in the files of the program.

mod command;
mod frames;
mod version;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_program::{ChildLauncher, GRACE, Launcher, Program, RunningProgram, end};
use copilot_sdk::{Client, ClientMode};
use tokio::sync::{Mutex, oneshot};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;

pub use command::ProgramOptions;

use frames::Frames;

/// How long the program can take to start.
const START_TIME: Duration = Duration::from_mins(1);
const MESSAGE_BYTES: usize = 64 * 1024 * 1024;

/// The way to get a connection, and the connection that is open.
pub(crate) struct Clients {
    source: Source,
    open: Mutex<Option<Arc<Connection>>>,
}

enum Source {
    /// The caller has a client.
    Given(Client),
    Program {
        options: Box<ProgramOptions>,
        launcher: Arc<dyn Launcher>,
    },
}

/// An open connection. The program ends when nobody has it any more.
pub(crate) struct Connection {
    pub(crate) client: Client,
    program: Option<Watched>,
}

impl Clients {
    pub(crate) fn given(client: Client) -> Self {
        Self::new(Source::Given(client))
    }

    pub(crate) fn program(options: ProgramOptions, launcher: Option<Arc<dyn Launcher>>) -> Self {
        let launcher = launcher.unwrap_or_else(|| Arc::new(ChildLauncher));
        Self::new(Source::Program {
            options: Box::new(options),
            launcher,
        })
    }

    fn new(source: Source) -> Self {
        Self {
            source,
            open: Mutex::default(),
        }
    }

    pub(crate) fn client(&self) -> Option<&Client> {
        match &self.source {
            Source::Given(client) => Some(client),
            Source::Program { .. } => None,
        }
    }

    pub(crate) fn options(&self) -> Option<&ProgramOptions> {
        match &self.source {
            Source::Given(_) => None,
            Source::Program { options, .. } => Some(options),
        }
    }

    /// The open connection, or a new one. Two calls at the same time get the same one.
    pub(crate) async fn start(&self) -> Result<Arc<Connection>> {
        let mut open = self.open.lock().await;
        if let Some(connection) = open.as_ref().filter(|open| open.is_alive()) {
            return Ok(Arc::clone(connection));
        }
        // A program that lost its connection is of no use.
        *open = None;
        let connection = match &self.source {
            Source::Given(client) => Connection {
                client: client.clone(),
                program: None,
            },
            Source::Program { options, launcher } => {
                let starting = apart(start(ProgramOptions::clone(options), Arc::clone(launcher)));
                let starting = timeout(START_TIME, starting).await;
                starting
                    .unwrap_or_else(|_| Err(late()))
                    .map_err(|error| not_started(&error))?
            }
        };
        // When this fails, or when nobody waits for it any more, the drop ends the program.
        let checked = timeout(START_TIME, version::check(&connection.client)).await;
        checked.unwrap_or_else(|_| Err(not_started(&late())))?;
        let connection = Arc::new(connection);
        *open = Some(Arc::clone(&connection));
        Ok(connection)
    }

    pub(crate) async fn is_started(&self) -> bool {
        self.open.lock().await.is_some()
    }

    /// Ends the program, also for the runs that still use it.
    pub(crate) async fn stop(&self) {
        let open = self.open.lock().await.take();
        if let Some(connection) = open
            && let Some(program) = &connection.program
        {
            // It saves the conversations now.
            if timeout(GRACE, connection.client.stop()).await.is_err() {
                connection.client.force_stop();
            }
            program.end().await;
        }
    }
}

fn late() -> Error {
    Error::new(ErrorKind::TimedOut, "it does not answer")
}

fn not_started(error: &Error) -> Error {
    let text = format!("Failed to start GitHub Copilot client: {error}");
    Error::new(ErrorKind::Agent, text).with_source(error.clone())
}

/// Does the work in a task of its own, which ends when nobody waits for it.
///
/// The tasks of the SDK live as long as the program. In the span of the first run they would keep this span open.
async fn apart<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    let mut task = JoinSet::new();
    task.spawn(work);
    match task.join_next().await {
        Some(Ok(result)) => result,
        _ => Err(Error::new(ErrorKind::Agent, "it stopped in the middle")),
    }
}

async fn start(options: ProgramOptions, launcher: Arc<dyn Launcher>) -> Result<Connection> {
    let command = command::command(&options)?;
    let here = || std::env::current_dir().unwrap_or_default();
    let folder = command.folder.clone().unwrap_or_else(here);
    let Program {
        output,
        input,
        running,
        ..
    } = launcher.launch(command).await?;
    let failed = |error| Error::new(ErrorKind::Agent, format!("{error}")).with_source(error);
    let output = Frames::new(output, options.max_message_bytes.unwrap_or(MESSAGE_BYTES));
    let client = match Client::from_streams(ClientMode::CodingAgent, output, input, folder) {
        Ok(client) => client,
        Err(error) => return Err(failed(error)),
    };
    let program = Some(Watched::new(&client, running));
    let connection = Connection { client, program };
    let checked = connection.client.verify_protocol_version().await;
    checked.map_err(failed)?;
    Ok(connection)
}

impl Connection {
    fn is_alive(&self) -> bool {
        !self.client.connection_closed().is_cancelled()
    }
}

/// A program with somebody who looks after it. It ends when the connection closes, for example after a message that is too long, and
/// when this value is dropped.
struct Watched {
    keep: std::sync::Mutex<Option<oneshot::Sender<()>>>,
    watcher: Mutex<JoinHandle<()>>,
}

impl Watched {
    fn new(client: &Client, mut running: Box<dyn RunningProgram>) -> Self {
        let closed = client.connection_closed();
        let (keep, dropped) = oneshot::channel::<()>();
        let watcher = tokio::spawn(async move {
            tokio::select! {
                // It closes its side too, and then the connection closes.
                _ = running.wait() => return,
                () = closed.cancelled() => {}
                _ = dropped => {}
            }
            end(running.as_mut()).await;
        });
        Self {
            keep: std::sync::Mutex::new(Some(keep)),
            watcher: Mutex::new(watcher),
        }
    }

    /// Ends the program and waits for its end.
    async fn end(&self) {
        let keep = self.keep.lock();
        drop(
            keep.unwrap_or_else(std::sync::PoisonError::into_inner)
                .take(),
        );
        let mut watcher = self.watcher.lock().await;
        if !watcher.is_finished() {
            // It gives the program a limited time.
            let _ = (&mut *watcher).await;
        }
    }
}
