//! A session whose tools run by themselves.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ModelCallInfo, Tool, ToolRunner};
use agent_framework_media::realtime::{
    ClientMessage, RealtimeOptions, RealtimeSession, RealtimeStream, ServerBody, ServerMessage,
    ServerMessageKind,
};

use super::Rules;
use super::drive::Drive;
use super::limits::Limits;

pub(super) struct ToolSession(Arc<Shared>);

/// What all readers of a session share.
pub(super) struct Shared {
    pub(super) session: Arc<dyn RealtimeSession>,
    pub(super) rules: Rules,
    /// The run that the session belongs to.
    pub(super) call: ModelCallInfo,
    /// The answers that began and have no end. The service takes no request for an answer before that.
    active: Mutex<HashSet<Option<String>>>,
    /// A new reader goes on with the counts of the one before. Only the person begins them again.
    limits: Mutex<Limits>,
}

impl ToolSession {
    pub(super) fn new(
        session: Arc<dyn RealtimeSession>,
        rules: Rules,
        call: ModelCallInfo,
    ) -> Self {
        Self(Arc::new(Shared {
            session,
            limits: Mutex::new(Limits::new(&rules)),
            rules,
            call,
            active: Mutex::default(),
        }))
    }
}

impl Shared {
    /// Nobody may wait for something else while this is open.
    pub(super) fn limits(&self) -> MutexGuard<'_, Limits> {
        self.limits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The tool with this name. A tool of the service never gets a call.
    pub(super) fn tool(&self, name: &str) -> Option<Tool> {
        let options = self.session.options();
        let known = options.as_ref().and_then(|options| options.tools.as_ref());
        let all = self.rules.tools.iter().chain(known.into_iter().flatten());
        let mut all = all.filter(|tool| !matches!(tool.runner(), ToolRunner::Service(_)));
        all.find(|tool| tool.name() == name).cloned()
    }

    /// Remembers which answers are open.
    pub(super) fn follow(&self, message: &ServerMessage) {
        let ServerBody::Response(answer) = &message.body else {
            return;
        };
        let id = answer.response_id.clone();
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        if message.kind == ServerMessageKind::RESPONSE_CREATED {
            active.insert(id);
        } else if message.kind == ServerMessageKind::RESPONSE_DONE {
            active.remove(&id);
        }
    }

    /// True while the model answers.
    pub(super) fn is_answering(&self) -> bool {
        let active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        !active.is_empty()
    }
}

impl RealtimeSession for ToolSession {
    fn options(&self) -> Option<Arc<RealtimeOptions>> {
        self.0.session.options()
    }

    fn send(&self, message: ClientMessage) -> BoxFuture<'_, Result<()>> {
        self.0.session.send(message)
    }

    fn receive(&self) -> RealtimeStream {
        let shared = Arc::clone(&self.0);
        let mut stream = RealtimeStream::generate(|out| Drive::new(shared).run(out));
        stream.follow(&self.0.call.stop);
        stream
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.0.session.close()
    }
}
