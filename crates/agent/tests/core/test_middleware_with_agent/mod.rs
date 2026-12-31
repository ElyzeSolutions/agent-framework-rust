//! Middleware of an agent, of one run and of a provider.

mod around_runs;
mod chat;
mod failures;
mod rebuild;
mod service_failures;
mod with_tools;

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Content, FunctionCall};
use agent_framework_core::{Middleware, MiddlewareFuture, Next, Stage, Tool};
use agent_framework_testkit::{answer, tool};

/// What happened, in order.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    pub fn add(&self, line: impl Into<String>) {
        self.0.lock().unwrap().push(line.into());
    }

    /// Gives all lines and forgets them.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

/// A middleware for any place that says when it starts and ends.
#[derive(Clone)]
pub struct Trace {
    name: &'static str,
    log: Log,
}

pub fn trace(name: &'static str, log: &Log) -> Trace {
    let log = log.clone();
    Trace { name, log }
}

impl<C: Stage> Middleware<C> for Trace {
    fn handle<'a>(&'a self, context: &'a mut C, next: Next<'a, C>) -> MiddlewareFuture<'a, C> {
        Box::pin(async move {
            self.log.add(format!("{}_before", self.name));
            next.run(context).await?;
            self.log.add(format!("{}_after", self.name));
            Ok(())
        })
    }
}

/// The lines of these middleware, one inside of the other.
pub fn nested(names: &[&str]) -> Vec<String> {
    let before = names.iter().map(|name| format!("{name}_before"));
    let after = names.iter().rev().map(|name| format!("{name}_after"));
    before.chain(after).collect()
}

fn weather() -> Tool {
    tool("sample_tool_function", &["location"], |values| {
        format!("Weather in {}: sunny", values["location"])
    })
}

fn weather_call(id: &str, place: &str) -> Content {
    let arguments = serde_json::json!({"location": place}).to_string();
    FunctionCall::new(id, "sample_tool_function", arguments).into()
}

/// The model calls the tool one time.
fn call() -> ChatResponse {
    answer(vec![weather_call("call_1", "Seattle")])
}
