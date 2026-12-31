//! The layers around a client for live sessions.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;

use super::logged::Logged;
use super::{RealtimeClient, RealtimeOptions, RealtimeRequest, RealtimeSession};
use crate::{Layers, ServiceInfo};

type Opened<'a> = BoxFuture<'a, Result<Arc<dyn RealtimeSession>>>;

impl Layers<dyn RealtimeClient> {
    /// Starts with the client that does the work.
    pub fn new(client: impl RealtimeClient + 'static) -> Self {
        Self::around(Arc::new(client))
    }

    /// Changes the options of each new session.
    pub fn configure(self, change: impl Fn(&mut RealtimeOptions) + Send + Sync + 'static) -> Self {
        self.layer(move |next| Arc::new(Configured { next, change }))
    }

    /// Writes each session to the log: `debug` without what is said, `trace` with it when the program also
    /// allows private data in its [`Telemetry`](agent_framework_core::telemetry::Telemetry).
    pub fn logged(self) -> Self {
        self.layer(|next| Arc::new(Logged(next)))
    }
}

struct Configured<F> {
    next: Arc<dyn RealtimeClient>,
    change: F,
}

impl<F: Fn(&mut RealtimeOptions) + Send + Sync> RealtimeClient for Configured<F> {
    fn info(&self) -> &ServiceInfo {
        self.next.info()
    }

    fn open(&self, mut request: RealtimeRequest) -> Opened<'_> {
        (self.change)(request.options.get_or_insert_default());
        self.next.open(request)
    }
}
