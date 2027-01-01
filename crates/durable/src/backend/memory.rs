//! A scheduler inside of this process.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Clock, SystemClock};
use durabletask::local_host::LocalHost;
use durabletask::wire::SignalEntityRequest;
use durabletask::{EntityId, start_request};
use serde_json::Value;
use tonic::Code;

use super::scheduler::{state_of, wrong_start};
use super::{Backend, EntitySignal, OrchestrationInfo, RunStart, fault, fault_of};
use crate::names::is_event_name;

/// A scheduler inside of this process, for tests and for a first try. It forgets everything when the program ends.
///
/// A clone is the same scheduler. Timers and signals for later follow the clock: with a clock that a test moves, a wait of a month
/// needs no time.
#[derive(Clone)]
pub struct MemoryHub(Arc<Inner>);

struct Inner {
    host: Mutex<LocalHost>,
    clock: Arc<dyn Clock>,
    /// Each worker has a number, so that its steps can go back when it is gone.
    workers: AtomicU64,
}

impl MemoryHub {
    /// A scheduler with the clock of the machine.
    #[must_use]
    pub fn new() -> Self {
        Self::with_clock(Arc::new(SystemClock))
    }

    /// A scheduler with this clock.
    #[must_use]
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self(Arc::new(Inner {
            host: Mutex::default(),
            clock,
            workers: AtomicU64::new(1),
        }))
    }

    pub(crate) fn next_worker(&self) -> u64 {
        self.0.workers.fetch_add(1, Ordering::Relaxed)
    }

    /// Uses the host at the time of the clock.
    pub(crate) fn with_host<T>(&self, run: impl FnOnce(&mut LocalHost) -> T) -> T {
        let mut host = self.0.host.lock().unwrap_or_else(PoisonError::into_inner);
        // A clock of the machine can go back. Then the time of the host stands still.
        let _is_later = host.advance_to(self.0.clock.wall().into());
        run(&mut host)
    }
}

impl Default for MemoryHub {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for MemoryHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryHub").finish_non_exhaustive()
    }
}

/// The calls are short and do no input or output, so each one is done before its future exists.
fn ready<'a, T: Send + 'a>(result: Result<T>) -> BoxFuture<'a, Result<T>> {
    Box::pin(std::future::ready(result))
}

impl Backend for MemoryHub {
    fn signal(&self, signal: EntitySignal) -> BoxFuture<'_, Result<()>> {
        if let Err(error) = signal.due() {
            return ready(Err(error));
        }
        let request = SignalEntityRequest {
            instance_id: signal.entity.to_string(),
            name: signal.operation,
            input: signal.input.map(|input| input.to_string()),
            scheduled_time: signal.at.map(Into::into),
            ..SignalEntityRequest::default()
        };
        let sent = self.with_host(|host| host.signal_entity(request));
        ready(sent.map_err(|error| fault("send a signal", &error)))
    }

    fn entity<'a>(&'a self, entity: &'a EntityId) -> BoxFuture<'a, Result<Option<String>>> {
        let found = self.with_host(|host| host.get_entity(entity, true));
        ready(Ok(found.and_then(|entity| entity.serialized_state)))
    }

    fn start(&self, start: RunStart) -> BoxFuture<'_, Result<()>> {
        let version = Some(start.version.as_str()).filter(|version| !version.is_empty());
        let request = start_request(&start.id, &start.name, version, start.input);
        let Ok(request) = request else {
            return ready(Err(wrong_start()));
        };
        let started = self.with_host(|host| host.start(request));
        let started = started.map(drop);
        ready(started.map_err(|code| fault_of("start an orchestration", code)))
    }

    fn run<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<OrchestrationInfo>>> {
        ready(match self.with_host(|host| host.metadata(id)) {
            Ok(state) => state_of(state).map(Some),
            Err(Code::NotFound) => Ok(None),
            Err(code) => Err(fault_of("read an orchestration", code)),
        })
    }

    fn raise<'a>(
        &'a self,
        id: &'a str,
        event: &'a str,
        input: Option<Value>,
    ) -> BoxFuture<'a, Result<()>> {
        // The scheduler refuses such a name, so a test must not go well with it.
        let sent = if is_event_name(event) {
            self.with_host(|host| host.raise(id, event, input))
        } else {
            Err(Code::InvalidArgument)
        };
        ready(sent.map_err(|code| fault_of("send an event", code)))
    }

    fn terminate<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>> {
        let ended = self.with_host(|host| host.terminate(id, None, true));
        ready(ended.map_err(|code| fault_of("end an orchestration", code)))
    }

    fn purge<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<bool>> {
        ready(match self.with_host(|host| host.purge(id)) {
            Ok(()) => Ok(true),
            Err(Code::NotFound) => Ok(false),
            Err(code) => Err(fault_of("remove an orchestration", code)),
        })
    }
}
