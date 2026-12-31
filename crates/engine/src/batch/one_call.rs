//! Runs one call: the middleware, the check of the arguments, the tool, and the result.

use std::any::Any;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{Content, Error, FunctionCall, JsonMap};
use agent_framework_core::{
    Endpoint, MiddlewareFuture, Next, Progress, ResultProperties, RunEvent, Tool, ToolCall,
    ToolContext, ToolError, ToolStatus,
};

use futures_util::FutureExt as _;

use super::changed::{Approved, is_replacement};
use super::classify::with_forced;
use super::waves::counts;
use super::{After, Ended, Executable, result};
use crate::run::Setup;

/// The error of a call whose middleware panicked.
const BROKEN: &str = "A middleware of the tool panicked.";

/// What all calls of a batch share.
pub(super) struct Scope {
    pub(super) setup: Arc<Setup>,
    /// The context of a tool, without the ids of its call.
    pub(super) context: ToolContext,
}

/// What is known about one call while it runs. It outlives the call, so a stop of the batch loses no result.
#[derive(Default)]
pub(super) struct Track {
    ended: Mutex<Option<Ended>>,
    /// The observer knows the start of the call and not its end.
    is_announced: AtomicBool,
    /// The tool works, or a middleware around it.
    is_working: AtomicBool,
    /// What the tool says about its work.
    pub(super) progress: Progress,
}

impl Track {
    /// The end of the call. A call that started and has no end has the status that the observer must hear.
    pub(super) fn take(&self) -> (Option<Ended>, Option<ToolStatus>) {
        let mut ended = self.ended.lock().unwrap_or_else(PoisonError::into_inner);
        let open = if self.is_working.load(Ordering::Acquire) {
            Some(ToolStatus::Uncertain)
        } else {
            let is_announced = self.is_announced.load(Ordering::Acquire);
            is_announced.then_some(ToolStatus::Refused)
        };
        (ended.take(), open)
    }

    fn end(&self, ended: Ended) {
        *self.ended.lock().unwrap_or_else(PoisonError::into_inner) = Some(ended);
        self.progress.close();
        self.is_working.store(false, Ordering::Release);
        self.is_announced.store(false, Ordering::Release);
    }
}

/// The innermost step: it checks the arguments and runs the tool.
struct Body {
    /// Arguments that are checked already. Middleware that does not change them causes no second check.
    checked: Option<JsonMap>,
    approved: Approved,
}

impl Endpoint<ToolCall> for Body {
    fn call<'a>(&'a self, call: &'a mut ToolCall) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(async move {
            self.approved.check(&call.arguments)?;
            // A tool that panics is a tool that failed. The middleware sees this error as each other one, so it can hide the text.
            let work = AssertUnwindSafe(call.run_tool(self.checked.as_ref()));
            let end = work.catch_unwind().await;
            end.unwrap_or_else(|panic| Err(ToolError::message(panic_text(&*panic))))
        })
    }
}

/// Runs one call and writes its end into the track. The answer is a reason to stop the batch.
pub(super) async fn one_call(
    scope: Arc<Scope>,
    executable: Executable,
    track: Arc<Track>,
) -> Option<Error> {
    let setup = &*scope.setup;
    let started = setup.config.clock.now();
    let call = ids_of(&executable.call);
    if let Err(error) = setup.keep_start(&call) {
        return Some(error);
    }
    let event = started_event(&executable.call);
    // The tool waits for the observer. Without a saved start, nobody knows after a crash that the tool ran.
    track.is_announced.store(true, Ordering::Release);
    if let Err(error) = setup.observe(event).await {
        return Some(error);
    }
    track.is_working.store(true, Ordering::Release);
    let id = crate::contents::id_of(&call).map(str::to_owned);
    let (ended, status) = run_call(&scope, executable, &track.progress).await;
    let abort = match &ended.after {
        After::Abort(error) => Some(error.clone()),
        After::End => {
            scope.context.control.mark_ending();
            None
        }
        After::Next => None,
    };
    let kept = setup.keep_result(&call, &ended);
    track.end(ended);
    let duration = setup.config.clock.now().saturating_duration_since(started);
    let end = RunEvent::tool_ended(id.unwrap_or_default(), status, duration);
    let verdict = setup.observe(end).await;
    abort.or(kept.err()).or(verdict.err())
}

/// The ids of a call. The tool gets the call itself.
fn ids_of(call: &Content) -> Content {
    let mut ids = Content::function_call("", "", "");
    if let (Some(ids), Some(call)) = (ids.as_function_call_mut(), call.as_function_call()) {
        ids.call_id.clone_from(&call.call_id);
        ids.id.clone_from(&call.id);
    }
    ids
}

pub(super) fn started_event(call: &Content) -> RunEvent {
    let call = call.as_function_call();
    let part = |read: fn(&FunctionCall) -> String| call.map_or_default(read);
    RunEvent::tool_started(
        part(|call| call.id.clone().unwrap_or_default()),
        part(|call| call.call_id.clone()),
        part(|call| call.name.clone()),
    )
}

async fn run_call(
    scope: &Scope,
    executable: Executable,
    progress: &Progress,
) -> (Ended, ToolStatus) {
    let Executable {
        call,
        tool,
        approval,
    } = executable;
    let Some(tool) = tool else {
        let ended = Ended {
            contents: vec![result::unknown(&call)],
            after: After::Next,
            counts: true,
        };
        return (ended, ToolStatus::Refused);
    };
    let is_counted = counts(Some(&tool));
    let mut state = prepare(&scope.context, &call, tool, approval);
    state.call.context.progress = progress.clone();
    let body = Body {
        checked: state.checked,
        approved: Approved::of(&call, &state.call),
    };
    let next = Next::new(&scope.setup.tool_middleware, &body);
    let properties = state.call.context.result_properties.clone();
    // A middleware can panic too. The other calls and the run go on. No middleware can hide this text, so it says nothing.
    let end = AssertUnwindSafe(next.run(&mut state.call));
    let end = end.catch_unwind().await;
    let end = end.unwrap_or_else(|_| Err(ToolError::message(BROKEN)));
    let new_request = body.approved.check_end(&state.call, &end);
    let end = new_request.map_or(end, |request| Err(ToolError::EndRun(Some(vec![request]))));
    if matches!(&end, Err(ToolError::EndRun(Some(own))) if own.iter().any(is_replacement)) {
        // A result of middleware is not for the arguments that the person sees now.
        state.call.output = None;
    }
    let (mut ended, status) = finish(&scope.setup, &call, state.call.output.take(), end);
    ended.counts &= is_counted;
    // The loop or middleware asks a person about this call. Only the tool knows which arguments the program sets.
    for content in &mut ended.contents {
        if is_about(content, state.call.tool()) {
            let request = std::mem::replace(content, Content::text(""));
            *content = with_forced(request, state.call.tool());
        }
    }
    if status == ToolStatus::Completed {
        let mut contents = ended.contents.iter_mut();
        if let Some(result) = contents.find(|content| content.as_function_result().is_some()) {
            result.additional_properties.extend(properties.take());
        }
    }
    (ended, status)
}

/// Is this a question to a person about a call of the tool?
fn is_about(content: &Content, tool: &Tool) -> bool {
    let call = content.as_approval_request();
    let call = call.and_then(|request| request.function_call.as_function_call());
    call.is_some_and(|call| call.name == tool.name())
}

fn panic_text(panic: &(dyn Any + Send)) -> String {
    let text = panic.downcast_ref::<&str>().copied();
    let text = text.or_else(|| panic.downcast_ref::<String>().map(String::as_str));
    format!("The tool panicked: {}", text.unwrap_or("no text"))
}

pub(super) struct Prepared {
    pub(super) call: ToolCall,
    checked: Option<JsonMap>,
}

/// Middleware sees checked arguments when they are right, and the raw ones when they are not. Then it can repair them.
pub(super) fn prepare(
    context: &ToolContext,
    call: &Content,
    tool: Tool,
    approval: Option<String>,
) -> Prepared {
    let body = call.as_function_call();
    let raw = body.map_or_default(FunctionCall::arguments_map);
    let checked = tool.check_arguments(raw.clone()).ok();
    let mut context = context.clone();
    context.result_properties = ResultProperties::default();
    if let Some(body) = body {
        context.id = body.id.clone().unwrap_or_default();
        context.call_id.clone_from(&body.call_id);
    }
    let call = ToolCall::new(tool, checked.clone().unwrap_or(raw), context);
    Prepared {
        call: match approval {
            Some(request_id) => call.approved().answers(request_id),
            None => call,
        },
        checked,
    }
}

/// Makes the parts of the call from its end. A result that a middleware set wins over the one in a signal.
fn finish(
    setup: &Setup,
    call: &Content,
    output: Option<Vec<Content>>,
    end: Result<(), ToolError>,
) -> (Ended, ToolStatus) {
    let config = &*setup.config;
    let ended = |contents, after| Ended {
        contents,
        after,
        counts: true,
    };
    let error = match end {
        Ok(()) => {
            let mut contents = output.unwrap_or_default();
            // A middleware can ask a person in the place of the tool. Then the tool did not run.
            if let [request] = contents.as_mut_slice()
                && request.as_approval_request().is_some()
            {
                result::adopt(request, call);
                let waiting = Ended {
                    counts: false,
                    ..ended(contents, After::Next)
                };
                return (waiting, ToolStatus::NeedsInput);
            }
            let contents = vec![result::of(call, contents)];
            return (ended(contents, After::Next), ToolStatus::Completed);
        }
        Err(error) => error,
    };
    match error {
        ToolError::EndRun(own) => {
            let is_new_request = own.iter().flatten().any(is_replacement);
            let contents = last_result(call, output.or(own).unwrap_or_default());
            if is_new_request {
                let waiting = Ended {
                    counts: false,
                    ..ended(contents, After::End)
                };
                return (waiting, ToolStatus::NeedsInput);
            }
            (ended(contents, After::End), ToolStatus::Completed)
        }
        ToolError::NeedsInput(contents) => {
            let contents = result::needs_input(call, contents, config);
            (ended(contents, After::Next), ToolStatus::NeedsInput)
        }
        ToolError::Abort(error) => {
            let output = output.map(|output| result::of(call, output));
            let contents = output.into_iter().collect();
            (ended(contents, After::Abort(error)), ToolStatus::Failed)
        }
        ToolError::InvalidArguments(problem) => {
            let content = result::bad_arguments(call, &problem, config);
            (ended(vec![content], After::Next), ToolStatus::BadArguments)
        }
        ToolError::Refused(reason) => {
            // Nothing failed and nothing ran. The model reads why.
            let refused = Ended {
                counts: false,
                ..ended(vec![result::text(call, reason)], After::Next)
            };
            (refused, ToolStatus::Refused)
        }
        other => {
            let content = result::failed(call, &other, config);
            (ended(vec![content], After::Next), ToolStatus::Failed)
        }
    }
}

/// The parts of a call that ends the run. A finished part or a request stays, with the ids of this call: a middleware can have written
/// the ids of another one. Everything else becomes the result.
fn last_result(call: &Content, mut contents: Vec<Content>) -> Vec<Content> {
    let is_ready = |content: &Content| {
        content.user_input_request
            || content.as_function_result().is_some()
            || content.as_approval_request().is_some()
    };
    match contents.as_mut_slice() {
        [content] if is_ready(content) => {
            result::adopt(content, call);
            contents
        }
        _ => vec![result::of(call, contents)],
    }
}
