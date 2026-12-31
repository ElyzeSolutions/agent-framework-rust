//! Decides about the questions and the tools of one run.

use std::collections::BTreeSet;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{Error, FunctionCall, JsonMap};
use agent_framework_core::{StopToken, Tool, ToolContext};
use async_trait::async_trait;
use copilot_sdk::handler::{PermissionHandler, PermissionResult};
use copilot_sdk::rpc::{PermissionDecision, PermissionDecisionReject};
use copilot_sdk::{PermissionRequestData, PermissionRequestKind, RequestId, SessionId};
use futures_util::FutureExt;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tracing::{Instrument, Span};
use uuid::Uuid;

use crate::approvals::{call_of, is_same_call, question_about, tool_of};
use crate::callbacks::{ApprovalCallback, PermissionCallback, PermissionQuestion};
use crate::events::text;
use crate::locks::Id;
use crate::permissions::{complete, is_yes, once};

/// Something that the run must know.
pub(crate) enum Signal {
    /// This call waits for a person. The text is the id that Copilot uses for the question.
    Question(String, Box<FunctionCall>),
    /// A tool of the framework ended.
    ToolDone,
    /// A tool says that it is not safe to go on.
    Abort(Error),
}

/// Who decides about the tools of the framework that need an approval.
#[derive(Clone)]
pub(crate) enum Guard {
    /// A person, by an approval request, or the function for permissions. The tool itself checks that there was a yes for the call.
    Person,
    /// A function that the tool asks.
    Callback(ApprovalCallback),
    /// The functions of the caller that Copilot asks before the tool.
    Caller,
}

pub(crate) struct Desk {
    /// The caller has a session, so a question can wait in it.
    pub(crate) can_wait: bool,
    pub(crate) permissions: Option<PermissionCallback>,
    pub(crate) guard: Guard,
    pub(crate) tools: Vec<Tool>,
    /// What a tool can know about the run.
    pub(crate) context: ToolContext,
    /// Stops all tools of the run, also when nobody reads the run any more.
    pub(crate) end: StopToken,
    pub(crate) signals: mpsc::UnboundedSender<Signal>,
    /// The span of the run. The SDK calls the tools from a task of its own.
    pub(crate) span: Mutex<Span>,
    pub(crate) state: Mutex<State>,
}

#[derive(Default)]
pub(crate) struct State {
    /// The calls that a person allowed. Each can run one time.
    pub(crate) allowed: Vec<FunctionCall>,
    /// The calls that the function for permissions allowed. The function hears each question of Copilot, so these answer no other one.
    answered: Vec<FunctionCall>,
    /// The locks of the run.
    pub(crate) locks: Vec<Id>,
    /// How many tools of the framework run now.
    running: usize,
}

/// A tool that runs. The drop says that it ended.
#[must_use = "the tool counts as finished when this value is dropped"]
pub(crate) struct Running(Arc<Desk>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.state().running -= 1;
        self.0.tell(Signal::ToolDone);
    }
}

impl Desk {
    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn span(&self) -> Span {
        let span = self.span.lock();
        span.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Ends the tools. The span of the run can end too, also when the SDK keeps this desk for a moment.
    pub(crate) fn close(&self) {
        self.end.stop("The run ended.");
        let mut span = self.span.lock().unwrap_or_else(PoisonError::into_inner);
        *span = Span::none();
    }

    pub(crate) fn tell(&self, signal: Signal) {
        // Nobody listens after the end of the run.
        let _ = self.signals.send(signal);
    }

    pub(crate) fn start_tool(self: &Arc<Self>) -> Running {
        self.state().running += 1;
        Running(Arc::clone(self))
    }

    pub(crate) fn has_running_tools(&self) -> bool {
        self.state().running > 0
    }

    /// The arguments that the program sets in a call of the tool of the framework with this name.
    pub(crate) fn forced(&self, name: &str) -> BTreeSet<String> {
        let tool = self.own(name);
        tool.map_or_default(|tool| tool.spec().forced_arguments.clone())
    }

    fn own(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name() == name)
    }

    /// A person allowed this call of a tool of the framework.
    pub(crate) fn allow(&self, call: FunctionCall) {
        if !call.hosted {
            self.state().allowed.push(call);
        }
    }

    /// Whether a person allowed this call. It counts one time.
    pub(crate) fn take_allowed(&self, name: &str, id: &str, arguments: &JsonMap) -> bool {
        let mut state = self.state();
        let state = &mut *state;
        let mut is_allowed = false;
        // Two answers about one call are one yes.
        for calls in [&mut state.allowed, &mut state.answered] {
            let mut calls_of = calls.iter();
            let place = calls_of.position(|call| is_same_call(call, name, id, arguments));
            is_allowed |= place.map(|place| calls.swap_remove(place)).is_some();
        }
        is_allowed
    }

    /// Keeps what the function for permissions said about a tool that needs an approval. The last answer about a call counts.
    fn note(&self, question: &Value, is_yes: bool) {
        let Some((name, arguments)) = tool_of(question) else {
            return;
        };
        if !matches!(self.guard, Guard::Person)
            || !self
                .own(name)
                .is_some_and(|tool| tool.spec().needs_approval)
        {
            return;
        }
        let id = text(question, "toolCallId").unwrap_or_default();
        let answered = &mut self.state().answered;
        answered.retain(|call| !is_same_call(call, name, id, &arguments));
        if is_yes {
            answered.push(FunctionCall::new(id, name, arguments));
        }
    }

    /// Asks the function for permissions about a call that Copilot starts without a question, for example after an answer "for the
    /// session".
    pub(crate) async fn ask_about(
        &self,
        session: SessionId,
        name: &str,
        id: &str,
        arguments: &JsonMap,
    ) -> bool {
        let Some(callback) = &self.permissions else {
            return false;
        };
        let question = question_about(name, id, arguments);
        let asked = PermissionQuestion {
            session_id: session,
            forced_arguments: self.forced(name),
            request_id: RequestId::new(format!("af-copilot-approval::{}", Uuid::new_v4())),
            data: PermissionRequestData {
                kind: Some(PermissionRequestKind::CustomTool),
                tool_call_id: Some(id.to_owned()),
                extra: json!({ "permissionRequest": question }),
                ..PermissionRequestData::default()
            },
        };
        let answer = ask(callback, asked).await;
        // Nobody can leave the question for a person here: the tool is about to start.
        answer.is_ok_and(|decision| decision.as_ref().is_some_and(is_yes))
    }

    /// The answer that needs no person. `None`: somebody must decide.
    fn known(&self, question: &Value, data: &PermissionRequestData) -> bool {
        let Some((name, arguments)) = tool_of(question) else {
            return false;
        };
        let Some(tool) = self.own(name) else {
            return false;
        };
        if self.permissions.is_none() && data.host_auto_approval_allowed() {
            // The developer said that nobody must decide, or the tool asks for itself.
            let is_free = match &self.guard {
                Guard::Person | Guard::Caller => !tool.spec().needs_approval,
                Guard::Callback(_) => true,
            };
            if is_free {
                return true;
            }
        }
        // Copilot can have two questions about one call: one for the hook, and one for the tool.
        let id = text(question, "toolCallId").unwrap_or_default();
        let allowed = &mut self.state().allowed;
        let known = allowed
            .iter_mut()
            .find(|known| is_same_call(known, name, id, &arguments));
        if let Some(known) = known {
            // From now on the yes is for this call only.
            id.clone_into(&mut known.call_id);
            return true;
        }
        false
    }

    async fn decide(
        &self,
        session: SessionId,
        id: RequestId,
        data: PermissionRequestData,
    ) -> PermissionResult {
        let question = Value::from(&data);
        let request = id.to_string();
        if self.known(&question, &data) {
            return PermissionResult::approve_once();
        }
        if let Some(callback) = &self.permissions {
            let tool = tool_of(&question).map(|(name, _)| name);
            let asked = PermissionQuestion {
                forced_arguments: tool.map_or_default(|name| self.forced(name)),
                session_id: session,
                request_id: id,
                data,
            };
            let answer = ask(callback, asked).await;
            self.note(
                &question,
                matches!(&answer, Ok(Some(decision)) if is_yes(decision)),
            );
            match answer {
                Ok(Some(decision)) => {
                    let decision = complete(decision, &question);
                    return PermissionResult::Decision {
                        decision,
                        context: None,
                    };
                }
                Ok(None) => {}
                Err(Failed) => return PermissionResult::user_not_available(),
            }
        }
        if !self.can_wait {
            return PermissionResult::user_not_available();
        }
        let call = call_of(&question, |name| self.own(name).is_some());
        self.tell(Signal::Question(request, Box::new(call)));
        // Copilot waits now, also after the end of this run.
        PermissionResult::NoResult
    }
}

/// The function for permissions gave no answer.
struct Failed;

/// Asks the function for permissions. One that fails or panics did not say yes.
async fn ask(
    callback: &PermissionCallback,
    asked: PermissionQuestion,
) -> Result<Option<PermissionDecision>, Failed> {
    let answer = AssertUnwindSafe(async { callback(asked).await });
    let answer = answer.catch_unwind().await;
    answer.ok().and_then(Result::ok).ok_or_else(|| {
        tracing::error!("The permission handler failed; denying the request.");
        Failed
    })
}

/// The desk as the SDK knows it.
pub(crate) struct Permissions(pub(crate) Arc<Desk>);

#[async_trait]
impl PermissionHandler for Permissions {
    async fn handle(
        &self,
        session_id: SessionId,
        request_id: RequestId,
        data: PermissionRequestData,
    ) -> PermissionResult {
        let decide = self.0.decide(session_id, request_id, data);
        decide.instrument(self.0.span()).await
    }
}

/// The answer of a person for the SDK.
pub(crate) fn answer(approved: bool, refusal: &str) -> PermissionDecision {
    if approved {
        return once();
    }
    PermissionDecision::Reject(PermissionDecisionReject {
        feedback: Some(refusal.to_owned()),
        ..PermissionDecisionReject::default()
    })
}
