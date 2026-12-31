//! Runs with an interpreter that really waits. Its programs are Rust functions.

#[cfg(feature = "pool")]
mod real;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Tool, ToolContext};
use agent_framework_monty::parts::Turns;
use agent_framework_monty::{MontyCodeActProvider, MontyOptions, ResourceLimits};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};
use tokio::sync::{Barrier, Notify};
use tokio::time::{sleep, timeout};

use crate::common::guest::{Guest, GuestError};
use crate::common::{errors, execute, files, guest, no_arguments, provider, texts, with_tools};

/// A tool without arguments that runs this.
fn action<F, B>(name: &str, run: F) -> Tool
where
    F: Fn(ToolContext) -> B + Send + Sync + 'static,
    B: Future<Output = ()> + Send + 'static,
{
    Tool::with_schema(name, "", no_arguments(), move |_: JsonMap, context| {
        run(context)
    })
}

fn pause() -> Tool {
    action("pause", |_| sleep(Duration::from_millis(50)))
}

fn paths(contents: &[Content]) -> Vec<&str> {
    files(contents).iter().map(|(path, _)| *path).collect()
}

/// `Path('/input/{code}.txt').write_text('{code}')`, and then `await {code}_wait()`, or `await pause()` without such a tool.
async fn write_and_wait(mut guest: Guest) -> Result<Value, GuestError> {
    let name = guest.program.code.lines().last().unwrap().to_owned();
    let path = guest.file(&format!("/input/{name}.txt")).await?;
    fs::write(path, &name).unwrap();
    let stubs = guest.program.type_stubs.clone().unwrap();
    let wait = format!("{name}_wait");
    let wait = if stubs.contains(&wait) {
        &wait
    } else {
        "pause"
    };
    guest.call(wait, json!({})).await
}

fn in_workspace(root: PathBuf, tools: Vec<Tool>) -> MontyOptions {
    MontyOptions {
        workspace_root: Some(root),
        ..with_tools(tools)
    }
}

#[tokio::test]
async fn test_duration_limits_allow_execution_without_mutating_configuration() {
    let seconds = |count| Some(Duration::from_secs(count));
    let usual = ResourceLimits::default;
    for limits in [
        ResourceLimits {
            max_memory: Some(64 * 1024 * 1024),
            max_feed_duration: seconds(5),
            ..usual()
        },
        ResourceLimits {
            max_turn_duration: seconds(5),
            ..usual()
        },
        ResourceLimits {
            max_feed_duration: seconds(5),
            max_turn_duration: seconds(1),
            ..usual()
        },
        ResourceLimits {
            max_feed_duration: None,
            ..usual()
        },
    ] {
        let runtime = guest(|guest| async move {
            guest.print("completed");
            Ok(Value::Null)
        });
        let options = MontyOptions {
            limits: limits.clone(),
            ..MontyOptions::default()
        };
        let provider = provider(runtime, options);
        let contents = execute(&provider.tool(), "print('completed')").await;
        assert_eq!(texts(&contents), ["completed\n"]);
        assert_eq!(*provider.limits(), limits);
    }
}

/// Says when the program is gone.
struct Gone(Arc<Notify>);

impl Drop for Gone {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

#[tokio::test]
async fn test_timeout_around_running_guest_code_returns_promptly_and_later_runs_recover() {
    let (started, gone) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let is_first = Arc::new(AtomicUsize::new(0));
    let runtime = {
        let gone = Arc::clone(&gone);
        guest(move |mut guest| {
            let gone = Arc::clone(&gone);
            let run = is_first.fetch_add(1, Ordering::SeqCst);
            async move {
                if run > 0 {
                    return Ok(json!(2));
                }
                let _gone = Gone(gone);
                guest.call("record", json!({})).await?;
                std::future::pending().await
            }
        })
    };
    let record = {
        let started = Arc::clone(&started);
        action("record", move |_| {
            started.notify_one();
            std::future::ready(())
        })
    };
    let tool = provider(runtime, with_tools(vec![record])).tool();
    let start = Instant::now();
    let run = timeout(Duration::from_millis(300), execute(&tool, "endless"));
    assert!(run.await.is_err());
    assert!(start.elapsed() < Duration::from_millis(1500));
    in_time(started.notified()).await;
    // The program ends together with the run.
    in_time(gone.notified()).await;
    assert_eq!(texts(&execute(&tool, "1 + 1").await), ["2"]);
}

#[tokio::test]
async fn test_concurrent_runs_sharing_a_writable_mount_capture_only_their_own_files() {
    let folder = tempfile::tempdir().unwrap();
    let options = in_workspace(folder.path().to_owned(), vec![pause()]);
    let tool = provider(guest(write_and_wait), options).tool();
    let both = async { tokio::join!(execute(&tool, "first"), execute(&tool, "second")) };
    let (first, second) = in_time(both).await;
    assert_eq!(paths(&first), ["/input/first.txt"]);
    assert_eq!(paths(&second), ["/input/second.txt"]);
}

#[tokio::test]
async fn test_concurrent_runs_without_a_writable_mount_overlap() {
    let barrier = Arc::new(Barrier::new(2));
    let rendezvous = action("rendezvous", move |_| {
        let barrier = Arc::clone(&barrier);
        async move {
            barrier.wait().await;
        }
    });
    let runtime = guest(|mut guest| async move { guest.call("rendezvous", json!({})).await });
    let tool = provider(runtime, with_tools(vec![rendezvous])).tool();
    // One after the other, the first call would wait for ever.
    let both = async { tokio::join!(execute(&tool, "code"), execute(&tool, "code")) };
    let (first, second) = in_time(both).await;
    assert!(errors(&first).is_empty() && errors(&second).is_empty());
}

#[tokio::test]
async fn test_runs_of_one_provider_take_turns_on_a_writable_mount() {
    let folder = tempfile::tempdir().unwrap();
    let (entered, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let first_wait = {
        let (entered, release) = (Arc::clone(&entered), Arc::clone(&release));
        action("first_wait", move |_| {
            let (entered, release) = (Arc::clone(&entered), Arc::clone(&release));
            async move {
                entered.notify_one();
                release.notified().await;
            }
        })
    };
    let second_wait = action("second_wait", |_| std::future::ready(()));
    let tools = vec![first_wait, second_wait.clone()];
    let options = in_workspace(folder.path().to_owned(), tools);
    let provider = provider(guest(write_and_wait), options);
    // Each run of an agent gets its own tool.
    let (first_run, second_run) = (provider.tool(), provider.tool());
    let first = tokio::spawn(async move { execute(&first_run, "first").await });
    in_time(entered.notified()).await;
    let second = tokio::spawn(async move { execute(&second_run, "second").await });
    sleep(Duration::from_millis(100)).await;
    assert_eq!(second_wait.call_count(), 0);
    release.notify_one();
    let (first, second) = (in_time(first).await, in_time(second).await);
    assert_eq!(paths(&first.unwrap()), ["/input/first.txt"]);
    assert_eq!(paths(&second.unwrap()), ["/input/second.txt"]);
}

#[tokio::test]
async fn test_host_tool_can_start_another_run_of_the_same_provider() {
    let folder = tempfile::tempdir().unwrap();
    let runtime = guest(|mut guest| async move {
        if guest.program.code.ends_with("1 + 1") {
            return Ok(json!(2));
        }
        let value = guest.call("nested", json!({})).await?;
        guest.print(value.as_str().unwrap());
        Ok(Value::Null)
    });
    let options = MontyOptions {
        turns: Turns::new(Duration::from_secs(5)),
        ..in_workspace(folder.path().to_owned(), vec![])
    };
    let provider = Arc::new(provider(runtime, options));
    let inner = provider.tool();
    let nested = Tool::with_schema(
        "nested",
        "",
        no_arguments(),
        move |_: JsonMap, context: ToolContext| {
            let inner = inner.clone();
            async move {
                let arguments = JsonMap::from_iter([("code".to_owned(), json!("1 + 1"))]);
                // The values of the run go with the call, as an agent inside of a tool gets them.
                let context = ToolContext {
                    values: context.values,
                    ..ToolContext::default()
                };
                let contents = inner.invoke(arguments, context).await.unwrap();
                contents[0].to_string()
            }
        },
    );
    provider.add_tools([nested]);
    let contents = in_time(execute(&provider.tool(), "print(await nested())")).await;
    assert_eq!(texts(&contents), ["2\n"]);
    assert_eq!(contents.len(), 1);
}

#[tokio::test]
async fn test_call_that_waits_too_long_for_its_turn_returns_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let (entered, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let block = {
        let (entered, release) = (Arc::clone(&entered), Arc::clone(&release));
        action("block", move |_| {
            let (entered, release) = (Arc::clone(&entered), Arc::clone(&release));
            async move {
                entered.notify_one();
                release.notified().await;
            }
        })
    };
    let runtime = guest(|mut guest| async move {
        if guest.program.code.ends_with("1 + 1") {
            return Ok(json!(2));
        }
        guest.call("block", json!({})).await
    });
    let options = MontyOptions {
        turns: Turns::new(Duration::from_millis(300)),
        ..in_workspace(folder.path().to_owned(), vec![block])
    };
    let tool = provider(runtime, options).tool();
    let holder = {
        let tool = tool.clone();
        tokio::spawn(async move { execute(&tool, "await block()").await })
    };
    in_time(entered.notified()).await;
    let waiting = in_time(execute(&tool, "1 + 1")).await;
    let details = errors(&waiting)[0].error_details.clone().unwrap();
    assert!(details.contains("waiting for another execute_code call"));
    release.notify_one();
    assert_eq!(errors(&in_time(holder).await.unwrap()).len(), 0);
    assert_eq!(texts(&in_time(execute(&tool, "1 + 1")).await), ["2"]);
}

#[tokio::test]
async fn test_tool_can_be_used_from_several_event_loops() {
    async fn two(tool: &Tool) -> Vec<Content> {
        let (mut one, other) = tokio::join!(execute(tool, "code"), execute(tool, "code"));
        one.extend(other);
        one
    }

    let folder = tempfile::tempdir().unwrap();
    let runtime = guest(|mut guest| async move { guest.call("pause", json!({})).await });
    let options = in_workspace(folder.path().to_owned(), vec![pause()]);
    let tool = provider(runtime, options).tool();
    let other = {
        let tool = tool.clone();
        std::thread::spawn(move || {
            let mut builder = tokio::runtime::Builder::new_current_thread();
            let runtime = builder.enable_time().build().unwrap();
            runtime.block_on(two(&tool))
        })
    };
    let here = in_time(two(&tool)).await;
    let there = other.join().unwrap();
    assert!(errors(&here).is_empty() && errors(&there).is_empty());
}

/// A tool that keeps the labels of its calls.
fn record() -> (Tool, Arc<Mutex<Vec<Value>>>) {
    let labels = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&labels);
    let schema = json!({
        "type": "object",
        "properties": {"label": {"type": ["string", "null"], "default": null}},
    });
    let tool = Tool::with_schema("record", "", schema, move |values: JsonMap, _| {
        let label = values.get("label").cloned().unwrap_or_default();
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(label);
        std::future::ready("recorded")
    });
    (tool, labels)
}

#[tokio::test]
async fn test_positional_tool_call_is_rejected_when_type_checking_is_bypassed() {
    let (record, labels) = record();
    // `await record("second")`
    let runtime = guest(|mut guest| async move {
        let call = ("record", vec![json!("second")], json!({}));
        guest.gather(vec![call]).await.remove(0)
    });
    let options = MontyOptions {
        detailed_errors: true,
        ..with_tools(vec![record])
    };
    let contents = execute(&provider(runtime, options).tool(), "code").await;
    let details = errors(&contents)[0].error_details.clone().unwrap();
    assert!(details.contains("record accepts keyword arguments only"));
    assert!(labels.lock().unwrap().is_empty());
}

#[tokio::test]
async fn test_keyword_tool_call_runs_and_omitted_parameters_use_defaults() {
    let (record, labels) = record();
    let runtime = guest(|mut guest| async move {
        guest.call("record", json!({"label": "named"})).await?;
        guest.call("record", json!({})).await
    });
    let contents = execute(&provider(runtime, with_tools(vec![record])).tool(), "code").await;
    assert_eq!(texts(&contents), ["\"recorded\""]);
    assert_eq!(*labels.lock().unwrap(), [json!("named"), Value::Null]);
}

#[tokio::test]
async fn test_typed_call_does_not_require_parameters_that_guest_code_cannot_supply() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&calls);
    let schema = json!({
        "type": "object",
        "properties": {"query": {"type": "string"}},
        "required": ["query"],
    });
    let lookup = move |values: JsonMap, context: ToolContext| {
        let query = values["query"].as_str().unwrap().to_owned();
        seen.lock().unwrap().push((query, context.id));
        std::future::ready("recorded")
    };
    let lookup = Tool::with_schema("lookup", "", schema, lookup);
    let runtime = guest(|mut guest| async move {
        let stubs = guest.program.type_stubs.clone().unwrap();
        assert!(stubs.contains("async def lookup(*, query: str) -> Any:"));
        guest.call("lookup", json!({"query": "x"})).await
    });
    let provider: MontyCodeActProvider = provider(runtime, with_tools(vec![lookup]));
    let contents = execute(&provider.tool(), "code").await;
    assert_eq!(errors(&contents).len(), 0);
    // The tool gets its context, and the code knows nothing of it.
    assert_eq!(*calls.lock().unwrap(), [("x".to_owned(), "/1".to_owned())]);
}
