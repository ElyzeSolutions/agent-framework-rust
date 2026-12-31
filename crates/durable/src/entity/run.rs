//! Runs the agent one time for a turn.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{AgentResponse, Error, JsonMap, Message, Result};
use agent_framework_core::{
    ChatOptions, MiddlewareSet, ResponseFormat, RunObserver, RunRequest as AgentRequest, Session,
    SkipHistories, ToolChoice, Values,
};
use agent_framework_transport::ServiceError;
use futures_util::StreamExt;
use serde_json::Value;

use super::Settings;
use super::guard::{NoTools, Progress, SeenInputs};
use crate::live::{LiveTurn, TurnInfo, answer_without_raw, update_without_raw};
use crate::request::{RunRequest, read_options};

/// The service does not know the last answer yet, although it gave it.
const NOT_FOUND: &str = "previous_response_not_found";
const TRIES: u32 = 3;
const PAUSE: Duration = Duration::from_millis(500);

/// One turn of the agent.
pub(super) struct Work<'a> {
    pub(super) settings: &'a Settings,
    pub(super) request: &'a RunRequest,
    pub(super) input: Vec<Message>,
    pub(super) session: Session,
    /// The session as the last turn left it.
    pub(super) saved_session: Option<&'a JsonMap>,
    pub(super) info: TurnInfo,
    /// Other programs that read the answer now, and that can stop the turn.
    pub(super) live: Option<LiveTurn>,
    /// Makes the observer of a run around this one.
    pub(super) observer: &'a (dyn Fn(Arc<Progress>) -> Arc<dyn RunObserver> + Sync),
}

/// How a run ended.
pub(super) struct Ended {
    pub(super) result: Result<AgentResponse>,
    /// The numbers of the input messages that the model got and that somebody keeps.
    pub(super) arrived: BTreeSet<usize>,
}

impl Work<'_> {
    /// Runs the agent until its end, or until somebody stops it. A stopped run ends in order, with an error.
    pub(super) async fn run(&self) -> Ended {
        let Some(live) = &self.live else {
            return self.run_agent().await;
        };
        tokio::select! {
            ended = self.run_agent() => ended,
            never = live.watch() => match never {},
        }
    }

    /// Runs the agent. When the service refuses the id of its own last answer, the run starts again: a service needs a moment before
    /// all its parts know a new answer.
    async fn run_agent(&self) -> Ended {
        let refused = |error| Ended {
            result: Err(error),
            arrived: BTreeSet::new(),
        };
        let mut options = match self.options() {
            Ok(options) => options,
            Err(error) => return refused(error),
        };
        let is_ours = self.service_keeps(&options) == Some(false);
        // The conversation of this run is in the state. An id that a service gave in an earlier run would bring another one.
        let service_id = is_ours.then(|| self.saved_service_id());
        if service_id.is_some() {
            self.session.set_service_id(None);
            options.conversation_id = Some(String::new());
        }
        let ended = self.try_until_known(&options).await;
        if let Some(id) = service_id {
            self.session.set_service_id(id);
        }
        ended
    }

    /// Whether the model service has the conversation of this turn.
    fn service_keeps(&self, options: &ChatOptions) -> Option<bool> {
        self.settings.agent.service_keeps(options)
    }

    /// The id of the conversation at the service before the turn.
    fn saved_service_id(&self) -> Option<Value> {
        let saved = self.saved_session?.get("service_session_id")?;
        (!saved.is_null()).then(|| saved.clone())
    }

    async fn try_until_known(&self, options: &ChatOptions) -> Ended {
        let before = snapshot(&self.session);
        let mut tries = 0;
        let mut last: Option<Error> = None;
        loop {
            let progress = Arc::new(Progress::default());
            let result = self.once(options, &progress).await;
            let is_same = || before.is_some() && snapshot(&self.session) == before;
            let is_again = tries < TRIES
                && result
                    .as_ref()
                    .is_err_and(|error| is_new_refusal(error, last.as_ref()))
                && progress.is_only_refused()
                && is_same();
            if is_again {
                tries += 1;
                tracing::debug!(tries, "the service does not know its last answer yet");
                tokio::time::sleep(PAUSE * tries).await;
                // Somebody else can hold the session, too.
                if is_same() {
                    last = result.err();
                    continue;
                }
            }
            let arrived = if result.is_ok() {
                progress.arrived()
            } else {
                // Only a service that keeps the conversation still has them.
                let id = self.session.service_id();
                progress.arrived_until(id.as_ref().and_then(Value::as_str))
            };
            return Ended { result, arrived };
        }
    }

    fn options(&self) -> Result<ChatOptions> {
        let mut options = read_options(&self.request.options)?;
        if options.response_format.is_none() {
            options
                .response_format
                .clone_from(&self.request.response_format);
        }
        if !self.request.enable_tool_calls {
            options.tool_choice = Some(ToolChoice::NONE);
        }
        Ok(options)
    }

    async fn once(&self, options: &ChatOptions, progress: &Arc<Progress>) -> Result<AgentResponse> {
        let mut middleware = MiddlewareSet::new().with_chat(SeenInputs(Arc::clone(progress)));
        if !self.request.enable_tool_calls {
            // A model can call a tool although it must not.
            middleware = middleware.with_tool(NoTools);
        }
        let mut values = Values::default();
        if self.service_keeps(options) == Some(true) {
            values.typed_mut().insert(SkipHistories);
        }
        let mut stream = self.settings.agent.respond(AgentRequest {
            values,
            input: self.input.clone(),
            session: Some(self.session.clone()),
            options: options.clone(),
            middleware,
            stop: self.live.as_ref().map_or_default(LiveTurn::token),
            observer: Some((self.observer)(Arc::clone(progress))),
            ..AgentRequest::default()
        });
        let listener = self.settings.listener.as_ref();
        while let Some(update) = stream.next().await {
            let update = update?;
            progress.has_update();
            if let Some(live) = &self.live {
                live.update(&update).await;
            }
            if let Some(listener) = listener {
                let update = update_without_raw(&update);
                heard(listener.update(&update, &self.info).await);
            }
        }
        let answer = stream.finish().await?;
        if let Some(listener) = listener {
            let answer = answer_without_raw(&answer);
            heard(listener.answer(&answer, &self.info).await);
        }
        Ok(answer)
    }

    /// The answer as a value, when the caller wants a form.
    ///
    /// # Errors
    ///
    /// The answer has another form.
    pub(super) fn value(&self, answer: &AgentResponse) -> Result<Option<Value>> {
        let options = self.options()?;
        let is_open = answer.user_input_requests().next().is_some();
        match options.response_format {
            None | Some(ResponseFormat::Text) => Ok(None),
            Some(_) if is_open => Ok(None),
            // Only the service knows what the form means.
            Some(ResponseFormat::Other(_)) => Ok(answer.parse().ok().flatten()),
            Some(_) => answer.parse(),
        }
    }
}

/// A listener that fails is no reason to lose the turn. Its error can have a text of the conversation.
pub(super) fn heard(result: Result<()>) {
    if let Err(error) = result {
        tracing::warn!(kind = ?error.kind(), "a listener of a durable turn failed");
    }
}

/// True when the service refused its own last answer. The refusal of the try before, inside of another error, is not a new one.
fn is_new_refusal(error: &Error, last: Option<&Error>) -> bool {
    let refusal = |error: &Error| -> Option<*const ServiceError> {
        let found = error.downcast_ref::<ServiceError>()?;
        (found.code.as_deref() == Some(NOT_FOUND)).then(|| std::ptr::from_ref(found))
    };
    refusal(error).is_some_and(|new| last.and_then(refusal) != Some(new))
}

/// What a run can have changed. A run makes empty places for its parts, and that is no change.
fn snapshot(session: &Session) -> Option<(Option<Value>, JsonMap)> {
    let mut state = session.state().ok()?;
    state.retain(|_, value| value.as_object().is_none_or(|value| !value.is_empty()));
    Some((session.service_id(), state))
}
