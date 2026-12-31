//! One run of an agent in the background.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, ContentKind, ErrorKind, Result};
use agent_framework_core::{Agent, RunRequest, StopToken};
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tracing::instrument::WithSubscriber as _;
use tracing::{Instrument as _, Span};

use super::state::BackgroundTaskStatus;

/// How a run ended.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Outcome {
    /// The text of the answer.
    Completed(String),
    /// Why there is no answer.
    Failed(String),
    /// Somebody stopped it.
    Canceled,
}

impl Outcome {
    fn of(answer: Result<AgentResponse>) -> Self {
        match answer {
            Ok(answer) => match open_question(&answer) {
                Some(text) => Self::Failed(text),
                None => Self::Completed(answer.text()),
            },
            Err(error) if error.kind() == ErrorKind::Cancelled => Self::Canceled,
            Err(error) => Self::Failed(error.message().to_owned()),
        }
    }

    pub(super) fn status(&self) -> BackgroundTaskStatus {
        match self {
            Self::Completed(_) => BackgroundTaskStatus::Completed,
            Self::Failed(_) | Self::Canceled => BackgroundTaskStatus::Failed,
        }
    }
}

/// What the agent asks a person. Nobody sees the question, so the task did not reach its end.
fn open_question(answer: &AgentResponse) -> Option<String> {
    let mut tools = BTreeSet::new();
    let mut has_question = false;
    for request in answer.user_input_requests() {
        has_question = true;
        let call = request.as_approval_request().map(|it| &it.function_call);
        match call.map(|call| &call.kind) {
            Some(ContentKind::FunctionCall(call)) => tools.insert(call.name.as_str()),
            Some(ContentKind::McpCall(call)) => tools.insert(call.tool_name.as_str()),
            _ => false,
        };
    }
    if !has_question {
        return None;
    }
    if tools.is_empty() {
        let text =
            "The agent needs an answer of a person, and nobody can give it to a background task.";
        return Some(text.to_owned());
    }
    let tools = Vec::from_iter(tools).join(", ");
    Some(format!(
        "The agent needs an approval for {tools}, and nobody can give it to a background task."
    ))
}

/// A run that works or ended. It stops when the last copy goes away.
pub(super) struct Execution {
    id: String,
    stop: StopToken,
    work: AbortHandle,
    outcome: watch::Receiver<Option<Arc<Outcome>>>,
}

impl Execution {
    /// Starts the run at once. It belongs to no other run: it has its own stop, and its log lines and spans only point to the caller.
    pub(super) fn start(agent: &Arc<dyn Agent>, id: String, mut request: RunRequest) -> Arc<Self> {
        let stop = StopToken::new();
        request.stop = stop.clone();
        let (sender, outcome) = watch::channel(None);
        let agent = Arc::clone(agent);
        let name = agent.info().name.clone().unwrap_or_default();
        // The span of the caller would stay open as long as a child of it.
        let span = tracing::info_span!(parent: None, "background_agent", agent = &*name);
        span.follows_from(Span::current());
        let work = async move {
            // It is the first value here, so it goes away last: who sees the end can use the session at once.
            let report = Report(sender);
            let answer = agent.respond(request).finish().await;
            report.tell(Outcome::of(answer));
        };
        let work = tokio::spawn(work.instrument(span).with_current_subscriber());
        Arc::new(Self {
            id,
            stop,
            work: work.abort_handle(),
            outcome,
        })
    }

    /// The id that the session keeps.
    pub(super) fn id(&self) -> &str {
        &self.id
    }

    /// The end, if it came.
    pub(super) fn outcome(&self) -> Option<Arc<Outcome>> {
        self.outcome.borrow().clone()
    }

    pub(super) fn is_running(&self) -> bool {
        self.outcome.borrow().is_none()
    }

    /// Waits for the end. Many can wait.
    pub(super) async fn ended(&self) -> Arc<Outcome> {
        let mut outcome = self.outcome.clone();
        let end = outcome.wait_for(Option::is_some).await;
        // `Report` always tells an end, so there is one.
        end.ok()
            .and_then(|end| end.clone())
            .unwrap_or_else(|| Arc::new(Outcome::Canceled))
    }

    /// Asks the run to stop in order.
    pub(super) fn stop(&self) {
        self.stop.stop("The background task was stopped.");
    }

    /// Ends the run at its next wait, whatever it does.
    pub(super) fn abort(&self) {
        self.work.abort();
    }
}

impl Drop for Execution {
    fn drop(&mut self) {
        self.abort();
    }
}

/// Tells the end of a run, also when the run panics or somebody aborts it.
struct Report(watch::Sender<Option<Arc<Outcome>>>);

impl Report {
    fn tell(&self, outcome: Outcome) {
        self.0.send_if_modified(|end| {
            let is_first = end.is_none();
            if is_first {
                *end = Some(Arc::new(outcome));
            }
            is_first
        });
    }
}

impl Drop for Report {
    fn drop(&mut self) {
        self.tell(if std::thread::panicking() {
            Outcome::Failed("The agent panicked.".to_owned())
        } else {
            Outcome::Canceled
        });
    }
}
