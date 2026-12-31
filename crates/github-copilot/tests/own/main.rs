//! What no test of the other languages checks: the approvals, the program, and what is secret.
#![cfg(test)]

mod approvals;
mod checks;
#[path = "../common/mod.rs"]
#[expect(dead_code, reason = "the other tests use more of it")]
mod common;
mod decisions;
mod identity;
mod notes;
#[cfg(unix)]
mod processes;
mod programs;
mod runs;
mod secrets;
mod telemetry;

use std::sync::{Arc, Mutex};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolContext};
use agent_framework_testkit::tool;
use serde_json::{Value, json};
use tokio::sync::Notify;

/// The arguments of each run of a tool.
type Runs = Arc<Mutex<Vec<JsonMap>>>;

/// A tool that needs a person.
fn delete(runs: &Runs) -> Tool {
    let runs = Arc::clone(runs);
    let run = move |arguments: &JsonMap| {
        runs.lock().unwrap().push(arguments.clone());
        "deleted".to_owned()
    };
    tool("delete", &["file"], run).needs_approval()
}

fn file(name: &str) -> Value {
    json!({ "file": name })
}

/// Tells the test about its drop.
struct Dropped(Arc<Notify>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

/// A tool that says when it runs and when somebody stopped it. It never ends by itself.
fn endless(started: &Arc<Notify>, dropped: &Arc<Notify>) -> Tool {
    let (started, dropped) = (Arc::clone(started), Arc::clone(dropped));
    let run = move |_: JsonMap, _: ToolContext| {
        let dropped = Dropped(Arc::clone(&dropped));
        started.notify_one();
        async move {
            let _dropped = dropped;
            std::future::pending::<String>().await
        }
    };
    Tool::with_schema("endless", "", json!({ "type": "object" }), run)
}
