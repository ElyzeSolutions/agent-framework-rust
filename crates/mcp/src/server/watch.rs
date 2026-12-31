//! Keeps the lists new while a connection is open.

use std::sync::{Arc, Weak};
use std::time::Duration;

use super::Core;
use super::connection::{Connection, Host, Open};
use crate::RemoteKind;
use crate::link::{ListWatch, McpHost as _, McpLink};

/// The wait before the stream of changes opens again. It doubles up to the maximum.
const FIRST_WAIT: Duration = Duration::from_millis(100);
const LONGEST_WAIT: Duration = Duration::from_secs(2);
/// A new connection does not wait longer than this for the stream.
const OPEN_LIMIT: Duration = Duration::from_secs(5);

const BOTH: [RemoteKind; 2] = [RemoteKind::Tool, RemoteKind::Prompt];

impl Core {
    /// Loads a list in the background.
    pub(crate) fn reload_later(self: &Arc<Self>, connection: &Arc<Connection>, kind: RemoteKind) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        self.distrust(connection, &[kind]);
        let core = Arc::clone(self);
        // The pool must see that nobody uses the connection.
        let place = Arc::downgrade(connection);
        let load = async move {
            let Some(connection) = place.upgrade() else {
                return;
            };
            if let Err(error) = core.reload(&connection, &[kind]).await {
                tracing::warn!(
                    server = core.settings.name,
                    cause = %core.trace.log_text(&error),
                    "the list of the MCP server did not load again, the old one stays"
                );
            }
        };
        connection.set_load(kind, runtime.spawn(load));
    }

    /// Loads the lists that came from an older link, in the background. The call that found it does not wait.
    pub(crate) fn reload_old_lists(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        open: &Arc<Open>,
    ) {
        let catalog = connection.catalog();
        for kind in BOTH {
            let is_old = catalog.is_older(kind, open.generation);
            if is_old && !connection.is_loading(kind) {
                self.reload_later(connection, kind);
            }
        }
    }

    /// Opens the stream of changes of a new server. It opens before the lists load, so no change is lost between them.
    pub(crate) async fn start_watch(self: &Arc<Self>, connection: &Arc<Connection>, open: &Open) {
        let facts = open.link.facts();
        if !facts.list_changes {
            return;
        }
        if facts.is_legacy {
            if self.has_given_link {
                tracing::warn!(
                    server = self.settings.name,
                    "Automatic legacy catalog refresh is unavailable for a caller-owned Client"
                );
            }
            return;
        }
        let first = tokio::time::timeout(OPEN_LIMIT, open.link.watch()).await;
        let first = match first {
            Ok(Ok(watch)) => Some(watch),
            Ok(Err(cause)) if cause.is_unknown_method() => return,
            // The background tries again.
            _ => None,
        };
        let watcher = Watcher {
            link: Arc::clone(&open.link),
            host: Arc::clone(&open.host),
            core: Arc::downgrade(self),
            connection: Arc::downgrade(connection),
        };
        connection.set_watch(tokio::spawn(watcher.run(first)));
    }
}

struct Watcher {
    link: Arc<dyn McpLink>,
    host: Arc<Host>,
    core: Weak<Core>,
    connection: Weak<Connection>,
}

impl Watcher {
    async fn run(self, mut watch: Option<Box<dyn ListWatch>>) {
        let mut wait = FIRST_WAIT;
        loop {
            if let Some(mut stream) = watch.take() {
                while let Some(notice) = stream.next().await {
                    wait = FIRST_WAIT;
                    self.host.notice(notice);
                }
            }
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(LONGEST_WAIT);
            if self.link.is_closed() {
                return;
            }
            match self.link.watch().await {
                Ok(stream) => {
                    watch = Some(stream);
                    self.load_all();
                }
                Err(cause) if cause.is_unknown_method() => return,
                Err(cause) => {
                    tracing::debug!(
                        cause = cause.name(),
                        "the stream of an MCP server did not open"
                    );
                }
            }
        }
    }

    /// Nobody told about changes while the stream was gone.
    fn load_all(&self) {
        if let (Some(core), Some(connection)) = (self.core.upgrade(), self.connection.upgrade()) {
            for kind in BOTH {
                core.reload_later(&connection, kind);
            }
        }
    }
}
