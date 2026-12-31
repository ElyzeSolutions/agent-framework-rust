//! Calls of tools out of the sandbox.

use std::fmt;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::JsonMap;
use agent_framework_tools::sandbox::HostFailure;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use super::control::Control;
use super::worker::Event;

/// Where a run waits for the result of a tool.
pub(super) type Reply = SyncSender<Result<Value, HostFailure>>;

/// The way from the run of now to its caller.
pub(super) struct Line {
    pub(super) events: UnboundedSender<Event>,
    pub(super) control: Arc<Control>,
}

/// Calls the tools of the program for a sandbox. The tools run in the task that asked for the code, not in the thread of the sandbox.
#[derive(Clone, Default)]
pub struct HostTools(Arc<Mutex<Option<Line>>>);

impl fmt::Debug for HostTools {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HostTools")
    }
}

impl HostTools {
    /// Calls a tool and blocks the thread until its result is there. `arguments` is a JSON object, or null without arguments. The code of a
    /// sandbox makes one call at a time.
    ///
    /// # Errors
    ///
    /// The code gets this as an exception.
    pub fn call(&self, name: &str, arguments: Value) -> Result<Value, HostFailure> {
        let arguments = match arguments {
            Value::Null => JsonMap::new(),
            Value::Object(arguments) => arguments,
            _ => {
                let text = "Tool arguments must be a JSON object.";
                return Err(HostFailure::new("TypeError", text));
            }
        };
        let ended = || HostFailure::new("RuntimeError", "The run has ended.");
        let (reply, answer) = sync_channel(1);
        let control = {
            let line = self.line();
            let line = line.as_ref().ok_or_else(ended)?;
            line.control.check().map_err(|_| ended())?;
            let name = name.to_owned();
            let call = Event::Call {
                name,
                arguments,
                reply,
            };
            line.events.send(call).map_err(|_| ended())?;
            Arc::clone(&line.control)
        };
        // The sender goes away when the caller does, and this ends too.
        let answer = match control.left() {
            Some(left) => answer.recv_timeout(left).ok(),
            None => answer.recv().ok(),
        };
        answer.unwrap_or_else(|| Err(ended()))
    }

    /// Calls go to this run until the answer goes away.
    pub(super) fn connect(&self, line: Line) -> Connected<'_> {
        *self.line() = Some(line);
        Connected(self)
    }

    fn line(&self) -> MutexGuard<'_, Option<Line>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Ends the way to the caller, also when the sandbox panics. A library can keep its [`HostTools`], and then the caller would wait for ever.
pub(super) struct Connected<'a>(&'a HostTools);

impl Drop for Connected<'_> {
    fn drop(&mut self) {
        *self.0.line() = None;
    }
}
