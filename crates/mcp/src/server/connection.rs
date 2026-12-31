//! The connection of one person to one server.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::Error;
use futures_util::future::join_all;
use tokio::task::JoinHandle;
use tokio::time::{Duration, Instant};

use super::catalog::Catalog;
use super::host::Host;
use super::pauses::Pauses;
use super::sign_in::Visits;
use crate::RemoteKind;
use crate::credentials::Identity;
use crate::link::{McpLink, SharedHeaders};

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
    /// Has a value when the link is closed. So several tasks can wait for one close.
    pub(crate) closed: tokio::sync::OnceCell<()>,
}

impl Open {
    /// Closes the link. When somebody closes it already, this waits for the end of that.
    async fn close(&self) {
        self.closed.get_or_init(|| self.link.close()).await;
    }
}

pub(crate) struct Connection {
    pub(crate) identity: Identity,
    /// The person of the connection, when the credentials name one.
    pub(crate) principal: Option<String>,
    pub(crate) headers: SharedHeaders,
    /// Who uses the connection now.
    pub(crate) visits: Visits,
    /// The lock is held while the program gets new headers.
    pub(crate) renewing: tokio::sync::Mutex<()>,
    pub(crate) pauses: Arc<Pauses>,
    /// The lock is held while a link opens. So several calls open only one.
    pub(crate) open: tokio::sync::Mutex<Option<Arc<Open>>>,
    /// Links that the program closed and that still wait for their calls, and lost links that still close.
    closing: Mutex<Vec<Arc<Open>>>,
    /// The lock is held while the lists load.
    pub(crate) loading: tokio::sync::Mutex<()>,
    /// Grows with each close by the program. Work that started before must not open a new link.
    closes: AtomicU64,
    catalog: Mutex<Arc<Catalog>>,
    work: Mutex<Work>,
    /// The server failed for this person. Until this time a run does not ask it again.
    rest: Mutex<Option<(Option<Instant>, Error)>>,
}

/// Work in the background.
#[derive(Default)]
struct Work {
    watch: Option<JoinHandle<()>>,
    tools: Option<JoinHandle<()>>,
    prompts: Option<JoinHandle<()>>,
}

impl Connection {
    pub(crate) fn new(
        identity: Identity,
        principal: Option<String>,
        headers: SharedHeaders,
    ) -> Self {
        Self {
            identity,
            principal,
            headers,
            visits: Visits::default(),
            renewing: tokio::sync::Mutex::new(()),
            pauses: Arc::default(),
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
        // A time that no clock can show never ends.
        let until = Instant::now().checked_add(time);
        *self.rest.lock().unwrap_or_else(PoisonError::into_inner) = Some((until, error));
    }

    /// The failure of before, when the server still rests.
    pub(crate) fn rest_error(&self) -> Option<Error> {
        let mut rest = self.rest.lock().unwrap_or_else(PoisonError::into_inner);
        if rest
            .as_ref()
            .and_then(|(until, _)| *until)
            .is_some_and(|until| until <= Instant::now())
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
                // The calls that are open can still have questions.
                open.host.stop_notices();
                closing.push(open);
            }
            // The server can have told something since the first stop. From now on nobody listens to this link, and the work of a link
            // that somebody opens later goes on.
            self.stop_work();
            closing.clone()
        };
        join_all(links.iter().map(|open| self.close_link(open))).await;
    }

    /// Closes a link that nothing can use any more, without a wait for its calls. It has a task of its own, and a later close of the
    /// connection waits for it too.
    pub(crate) fn retire(self: &Arc<Self>, open: Arc<Open>) -> JoinHandle<()> {
        open.host.end();
        self.closing().push(Arc::clone(&open));
        let connection = Arc::clone(self);
        tokio::spawn(async move {
            open.close().await;
            connection
                .closing()
                .retain(|other| !Arc::ptr_eq(other, &open));
        })
    }

    async fn close_link(&self, open: &Arc<Open>) {
        let _no_call = open.in_use.write().await;
        let is_same = |other: &Arc<Open>| Arc::ptr_eq(other, open);
        // Another close can have done it while this one waited.
        let is_waiting = self.closing().iter().any(is_same);
        if is_waiting {
            open.close().await;
            open.host.end();
            self.closing().retain(|other| !is_same(other));
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stop_work();
    }
}
