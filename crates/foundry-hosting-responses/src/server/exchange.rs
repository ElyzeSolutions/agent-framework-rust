//! One request with everything that the host found out about it.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{StopToken, Values};
use agent_framework_foundry::toolbox::HostedRequest;
use agent_framework_foundry_hosting::{RequestContext, RequestScope};
use agent_framework_hosting::Journal;
use agent_framework_hosting::Outlet;

use crate::answer::Answer;
use crate::failure::{Failure, Result};
use crate::request::ResponsesRequest;
use crate::store::{ResponseOwner, ResponseStore};

/// How the caller wants the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mode {
    pub(crate) stream: bool,
    pub(crate) background: bool,
    pub(crate) stored: bool,
}

impl Mode {
    /// Only an answer in the background with events can be read again.
    pub(super) const fn can_replay(self) -> bool {
        self.stream && self.background && self.stored
    }
}

/// One turn, for the agent or the workflow behind the host.
#[derive(Clone)]
pub(crate) struct Exchange {
    /// The body without private notes.
    pub(crate) body: Arc<JsonMap>,
    pub(crate) context: RequestContext,
    /// Who asks in which sandbox, or why the service did not say it.
    pub(crate) scope: Result<RequestScope, Arc<str>>,
    /// The owner of the saved sessions. `None` is everybody on your own machine.
    pub(crate) owner_scope: Option<RequestScope>,
    pub(crate) owner: ResponseOwner,
    pub(crate) store: Arc<dyn ResponseStore>,
    pub(crate) id: Arc<str>,
    pub(crate) conversation: Option<Arc<str>>,
    pub(crate) previous: Option<Arc<str>>,
    pub(crate) session_id: Arc<str>,
    /// The input. Stored items are in the place of their names.
    pub(crate) items: Arc<Vec<JsonMap>>,
    /// The ids of the same items in the store.
    pub(crate) item_ids: Vec<String>,
    /// The ids of the items before the input.
    pub(crate) history: Vec<String>,
    pub(crate) mode: Mode,
    /// The host goes on with an answer after a restart.
    pub(crate) is_recovery: bool,
    /// The caller left, or cancelled the answer.
    pub(crate) stop: StopToken,
    /// The server ends.
    pub(crate) closing: StopToken,
}

impl Exchange {
    /// The request for a parser and for a function that makes an agent.
    pub(crate) fn request(&self) -> Result<ResponsesRequest> {
        let scope = self.scope.clone();
        let scope = scope.map_err(|text| Failure::public(text.to_string()))?;
        let mut request = ResponsesRequest::new(
            JsonMap::new(),
            scope,
            self.context.clone(),
            Arc::clone(&self.id),
            Vec::new(),
        );
        request.raw_request = Arc::clone(&self.body);
        request.items = Arc::clone(&self.items);
        request.conversation_id.clone_from(&self.conversation);
        request.is_recovery = self.is_recovery;
        Ok(request)
    }

    /// The answer or the conversation that this turn goes on with.
    pub(crate) fn from(&self) -> Option<&str> {
        self.conversation.as_deref().or(self.previous.as_deref())
    }

    /// Tells a toolbox who asks. All of it comes from the headers of the service.
    pub(crate) fn hosted_request(&self) -> HostedRequest {
        let mut hosted = HostedRequest::new();
        if let Some(user) = &self.context.user_id {
            hosted = hosted.user(user.to_string());
        }
        if let Some(call) = &self.context.call_id {
            // Two answers for the same call can work at the same time, and the first one must not end the connection of the other one.
            hosted = hosted.call(call.as_str()).run(&*self.id);
        }
        hosted
    }

    /// Tools find here who asks.
    pub(crate) fn values(&self) -> Values {
        Values::new()
            .with(self.context.clone())
            .with(self.hosted_request())
    }

    /// True when the caller does not want the answer any more.
    pub(crate) fn is_cancelled(&self) -> bool {
        self.stop.is_stopped()
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stop.is_stopped() || self.closing.is_stopped()
    }

    /// Does work that can end where it is when nobody wants the answer any more. `None`: somebody stopped it.
    ///
    /// Work that is done counts, also when somebody stops it at the same moment. It can be the name of work at a service, and without the
    /// name nobody can stop that.
    pub(crate) async fn unless_stopped<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        if self.is_stopped() {
            return None;
        }
        tokio::select! {
            biased;
            done = work => Some(done),
            _ = self.stop.stopped() => None,
            _ = self.closing.stopped() => None,
        }
    }
}

/// How long an event waits for its reader when the server ends.
const LAST: Duration = Duration::from_secs(1);

/// Where the events of an answer go.
#[derive(Debug)]
pub(crate) enum Sink {
    /// Nobody reads them.
    Nowhere,
    /// To one reader that stops the answer when it leaves.
    Reader(Outlet<String>),
    /// To a journal that many can read.
    Journal(Journal<String>),
}

impl Sink {
    pub(super) const fn wants_events(&self) -> bool {
        !matches!(self, Self::Nowhere)
    }

    /// Sends the new events. A reader that is slow must not hold the end of the server, but one that reads gets the last event.
    pub(crate) async fn flush(&self, answer: &mut Answer, closing: &StopToken) {
        for event in answer.take_events() {
            match self {
                Self::Nowhere => {}
                Self::Reader(out) => {
                    let too_long = async {
                        closing.stopped().await;
                        tokio::time::sleep(LAST).await;
                    };
                    tokio::select! {
                        biased;
                        () = out.send(event) => {}
                        () = too_long => return,
                    }
                }
                Self::Journal(journal) => {
                    let size = event.len();
                    journal.write(event, size);
                }
            }
        }
    }
}
