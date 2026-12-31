//! A server with its stores on the disk that is lost in the middle of a workflow, and the next one with the same folder.
//!
//! Python kills a process. Here the runtime of the server is thrown away, so nothing in it can end in order.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::Content;
use agent_framework_foundry_hosting::{HostConfig, WorkflowSource, WorkflowTurn};
use agent_framework_foundry_hosting_responses::{ResponsesRequest, ResponsesWorkflowHost};
use agent_framework_workflows::{Context, DataValue, Executor, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::support::crash::crash;
use crate::support::flows::{broken, texts};
use crate::support::signal::Signal;
use crate::support::{Caller, Reader, local, of_type};

const COMPLETE: &str = "Countdown complete.";

/// What one round says for its number.
type Says = fn(i64) -> Vec<DataValue>;

/// Counts down to zero with one round for each number. `is_once`: only one number.
fn countdown(name: &str, says: Says, is_once: bool) -> Workflow {
    let step = move |left: i64, ctx: Context<i64, DataValue>| async move {
        if left <= 0 {
            ctx.output(DataValue::new(COMPLETE.to_owned()));
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        for value in says(left) {
            ctx.output(value);
        }
        ctx.send(if is_once { 0 } else { left - 1 });
        Ok(())
    };
    let step = Executor::function("countdown", step).unwrap();
    let build = WorkflowBuilder::new(&step).name(name).edge(&step, &step);
    build.build().unwrap()
}

fn text(text: String) -> DataValue {
    DataValue::new(text)
}

fn one_text(left: i64) -> Vec<DataValue> {
    vec![text(left.to_string())]
}

fn two_texts(left: i64) -> Vec<DataValue> {
    vec![
        text(format!("first-{left}")),
        text(format!("second-{left}")),
    ]
}

fn call(left: i64) -> Vec<DataValue> {
    let id = format!("call_{left}");
    let arguments = json!({"number": left}).to_string();
    let result = format!("{left} is a deterministic number.");
    vec![
        DataValue::new(Content::function_call(&*id, "get_number_fact", arguments)),
        DataValue::new(Content::function_result(id, result)),
        text(format!("The number is {left}.")),
    ]
}

/// The server of this folder. It uses the stores of a host without settings.
fn server(folder: &Path, make: impl Fn() -> Workflow + Send + Sync + 'static) -> Caller {
    let source = WorkflowSource::new(move |_| {
        let workflow = make();
        async move { Ok(workflow) }
    });
    let parse = |request: Arc<ResponsesRequest>| {
        let text = request.input_text();
        let number = text.split(' ').find_map(|word| word.parse::<i64>().ok());
        let turn = number.map(WorkflowTurn::input);
        std::future::ready(turn.ok_or_else(|| broken("no number")))
    };
    let config = HostConfig {
        state_root: folder.to_owned(),
        ..local()
    };
    Caller::new(
        ResponsesWorkflowHost::new(source, parse).recover_background(),
        config,
    )
}

/// Starts an answer, loses the server after so many items, and gives the answer of the next server.
async fn crash_and_recover(
    make: impl Fn() -> Workflow + Clone + Send + Sync + 'static,
    input: &'static str,
    crash_after: usize,
) -> Value {
    const ID: &str = "caresp_0123456789abcdef00crash0crash0crash0crash0crash012";
    let folder = tempfile::tempdir().unwrap();
    let is_time = Arc::new(AtomicBool::new(false));
    let (path, seen, own) = (folder.path().to_owned(), Arc::clone(&is_time), make.clone());
    let work = move || async move {
        let caller = server(&path, own).with_header("x-agent-response-id", ID);
        let body = json!({"input": input, "store": true, "background": true, "stream": true});
        let mut reader = Reader::new(caller.open(&body).await);
        for _ in 0..crash_after {
            reader.until("response.output_item.done").await;
        }
        seen.store(true, Ordering::SeqCst);
        // Nobody may end the work in order now.
        Signal::default().wait().await;
    };
    crash(work, move || is_time.load(Ordering::SeqCst)).await;
    let next = server(folder.path(), make);
    let answer = next.until_done(ID).await;
    assert_eq!(answer["status"], "completed", "{answer}");
    answer
}

/// The texts of a countdown from six.
fn expected(says: fn(i64) -> Vec<String>) -> Vec<String> {
    let texts = (1..=6).rev().flat_map(says);
    texts.chain([COMPLETE.to_owned()]).collect()
}

#[tokio::test]
async fn test_countdown_workflow_crash_and_recover() {
    for crash_after in [1, 3, 6] {
        let make = || countdown("countdown-workflow", one_text, false);
        let answer = crash_and_recover(make, "Count down from 6", crash_after).await;
        assert_eq!(texts(&answer), expected(|left| vec![left.to_string()]));
    }
}

#[tokio::test]
async fn test_paired_yield_workflow_crash_and_recover() {
    for crash_after in [1, 2, 6] {
        let make = || countdown("paired-yield-workflow", two_texts, false);
        let answer = crash_and_recover(make, "Count down from 6", crash_after).await;
        let both = |left| vec![format!("first-{left}"), format!("second-{left}")];
        assert_eq!(texts(&answer), expected(both));
    }
}

#[tokio::test]
async fn test_tool_call_workflow_crash_and_recover() {
    for crash_after in [1, 3] {
        let make = || countdown("tool-call-workflow", call, true);
        let answer = crash_and_recover(make, "Look up a fact about 7", crash_after).await;
        let output = answer["output"].as_array().unwrap();
        for kind in ["function_call", "function_call_output"] {
            let items = of_type(output, kind);
            assert_eq!(items.len(), 1, "{kind}");
            assert_eq!(items[0]["call_id"], "call_7");
        }
        assert_eq!(texts(&answer), ["The number is 7.", COMPLETE]);
    }
}
