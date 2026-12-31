//! Calls that wait for a person.
//!
//! Claude Code can lay a call aside: a hook before the call says `defer`, the program ends, and the next program with the same
//! conversation starts with this one call again. Then the hook is asked a second time, and now there is an answer.
//!
//! Claude Code does not lay a call aside that stands beside others, and it asks its own questions only after the hook. Such a call is
//! refused with the request to make it again alone. Then the hook lays it aside.

mod record;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::same_arguments;
use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

pub(crate) use record::{Decision, keep, request, take_answers};

use crate::callbacks::{Hook, PermissionAnswer, PermissionCallback, PermissionQuestion};
use crate::tools::own_name;
use crate::wire::{take_map, take_text};

/// What Claude reads about a call that a person refused.
const REFUSED: &str = "Error: Tool call invocation was rejected by user.";
/// What Claude reads about a call that nobody decided.
const PASSED: &str = "The person did not allow this call and sent a new message.";

/// Whether a tool of the framework may run.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    /// A person allowed this call.
    Open,
    /// No, and this is the text for Claude.
    Refused(String),
    /// Nobody was asked, and nobody can be.
    Unknown,
}

/// The calls of one run that need a person.
#[derive(Default)]
pub(crate) struct Approvals(Mutex<State>);

#[derive(Default)]
struct State {
    /// The caller has a session, so a call can wait in it.
    can_wait: bool,
    /// Tools of the framework that need a person.
    guarded: Vec<String>,
    /// The answer of the person to the call that waited.
    decision: Option<Decided>,
    /// Calls that Claude makes again, alone.
    asked: Vec<(String, JsonMap)>,
}

/// An answer counts one time for the hook, and one time for the call after it.
struct Decided {
    decision: Decision,
    hook_done: bool,
    call_done: bool,
}

impl Approvals {
    /// `guarded` are the full names of the tools of the framework that need a person.
    pub(crate) fn new(guarded: Vec<String>, decision: Option<Decision>) -> Self {
        let decision = decision.map(|decision| Decided {
            decision,
            hook_done: false,
            call_done: false,
        });
        Self(Mutex::new(State {
            guarded,
            decision,
            ..State::default()
        }))
    }

    /// From now on a call can wait for a person, or not.
    pub(crate) fn set_can_wait(&self, can_wait: bool) {
        self.state().can_wait = can_wait;
    }

    /// The hook before each call.
    pub(crate) fn hook(self: &Arc<Self>) -> Hook {
        let approvals = Arc::clone(self);
        Hook::new("PreToolUse", move |input| {
            std::future::ready(Ok(approvals.before_call(input)))
        })
    }

    /// The answer to the questions of Claude Code.
    pub(crate) fn permissions(self: &Arc<Self>) -> PermissionCallback {
        let approvals = Arc::clone(self);
        Arc::new(move |question| Box::pin(std::future::ready(Ok(approvals.answer(question)))))
    }

    /// Whether this call of a tool of the framework may run. `id` is the one that Claude Code uses for the call, if it tells it.
    pub(crate) fn gate(&self, id: Option<&str>, name: &str, input: &JsonMap) -> Gate {
        let mut state = self.state();
        match state.decide_call(id, name, input) {
            Some(Ok(())) => Gate::Open,
            Some(Err(text)) => Gate::Refused(text.to_owned()),
            None if state.can_wait => Gate::Refused(state.ask_again(name, input)),
            None => Gate::Unknown,
        }
    }

    fn before_call(&self, mut input: JsonMap) -> JsonMap {
        let name = take_text(&mut input, "tool_name").unwrap_or_default();
        let arguments = take_map(&mut input, "tool_input");
        let id = take_text(&mut input, "tool_use_id");
        let mut state = self.state();
        let output = match state.decide_hook(id.as_deref(), &name, &arguments) {
            Some(Ok(())) => json!({ "permissionDecision": "allow" }),
            Some(Err(text)) => {
                json!({ "permissionDecision": "deny", "permissionDecisionReason": text })
            }
            // An agent inside of Claude Code cannot wait. Its call goes the usual way, and there it is refused.
            None if state.must_wait(&name, &arguments) && !input.contains_key("agent_id") => {
                json!({ "permissionDecision": "defer" })
            }
            None => return JsonMap::new(),
        };
        let mut output = output;
        if let Some(output) = output.as_object_mut() {
            output.insert("hookEventName".to_owned(), "PreToolUse".into());
        }
        JsonMap::from_iter([("hookSpecificOutput".to_owned(), output)])
    }

    fn answer(&self, question: PermissionQuestion) -> PermissionAnswer {
        let (name, input) = (question.tool_name, question.input);
        let id = question.tool_use_id;
        let mut state = self.state();
        let message = match state.decide_call(id.as_deref(), &name, &input) {
            Some(Ok(())) => return PermissionAnswer::Allow { input: None },
            Some(Err(text)) => text.to_owned(),
            None if state.can_wait => state.ask_again(&name, &input),
            None => String::new(),
        };
        PermissionAnswer::Deny {
            message,
            interrupt: false,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

type Verdict = Option<Result<(), &'static str>>;

impl State {
    /// The decision, if it is about this call: the same id, the same tool and the same arguments.
    fn decided(&mut self, id: Option<&str>, name: &str, input: &JsonMap) -> Option<&mut Decided> {
        self.decision.as_mut().filter(|known| {
            // Some versions call a tool without an id. Claude Code calls only what the hook let through, and the hook saw the id.
            let is_same = id.map_or(known.hook_done, |id| known.decision.call_id == id);
            is_same && known.decision.name == name && same_arguments(&known.decision.input, input)
        })
    }

    fn decide_hook(&mut self, id: Option<&str>, name: &str, input: &JsonMap) -> Verdict {
        let known = self
            .decided(id, name, input)
            .filter(|known| !known.hook_done)?;
        known.hook_done = true;
        // Claude Code runs its own tool now, and it does not come back for this call. A tool of the framework comes to the gate.
        if known.decision.approved != Some(true) || own_name(name).is_none() {
            known.call_done = true;
        }
        Some(known.decision.verdict())
    }

    fn decide_call(&mut self, id: Option<&str>, name: &str, input: &JsonMap) -> Verdict {
        let known = self
            .decided(id, name, input)
            .filter(|known| !known.call_done)?;
        (known.hook_done, known.call_done) = (true, true);
        Some(known.decision.verdict())
    }

    fn must_wait(&self, name: &str, input: &JsonMap) -> bool {
        let is_asked = |(known, arguments): &(String, JsonMap)| {
            known == name && same_arguments(arguments, input)
        };
        self.can_wait
            && (self.guarded.iter().any(|known| known == name) || self.asked.iter().any(is_asked))
    }

    /// The text that asks Claude to make a call again, so that the hook can lay it aside.
    fn ask_again(&mut self, name: &str, input: &JsonMap) -> String {
        if !self.must_wait(name, input) {
            self.asked.push((name.to_owned(), input.clone()));
        }
        "A person must allow this call. Make the same call again with the same arguments, as the only call of your answer. Then the person is asked. An agent that works for another agent cannot ask: it leaves the call to the other one.".to_owned()
    }
}

impl Decision {
    fn verdict(&self) -> Result<(), &'static str> {
        match self.approved {
            Some(true) => Ok(()),
            Some(false) => Err(REFUSED),
            None => Err(PASSED),
        }
    }
}

/// The call that Claude Code laid aside, as the result of a run tells it.
pub(crate) fn deferred(result: &JsonMap) -> Option<(String, String, JsonMap)> {
    let mut call = result
        .get("deferred_tool_use")
        .and_then(Value::as_object)?
        .clone();
    let id = take_text(&mut call, "id")?;
    let name = take_text(&mut call, "name")?;
    Some((id, name, take_map(&mut call, "input")))
}
