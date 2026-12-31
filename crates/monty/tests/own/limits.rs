//! Limits that hold on this side, also with a broken interpreter.

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{BoxFuture, Tool, ToolContext, ToolError};
use agent_framework_monty::parts::{CaptureLimits, MountStates, WalkLimits};
use agent_framework_monty::{
    FileMount, MontyError, MontyOptions, MontyRuntime, MountMode, Program, ResourceLimits, Started,
    Step,
};
use serde_json::{Value, json};

use crate::common::{
    Play, Script, errors, execute, files, guest, idle, no_arguments, provider, texts, try_execute,
    with_tools,
};

#[tokio::test]
async fn code_without_text_is_a_wrong_argument() {
    let tool = idle(MontyOptions::default()).tool();
    for code in ["", " \n\t"] {
        let result = try_execute(&tool, code, ToolContext::default()).await;
        assert!(matches!(result, Err(ToolError::InvalidArguments(_))));
    }
}

#[tokio::test]
async fn one_code_makes_only_so_many_calls_of_tools() {
    let tool = Tool::with_schema("free", "", no_arguments(), |_: JsonMap, _| async { "ok" });
    let runtime = guest(|mut guest| async move {
        let mut kinds = Vec::new();
        for _ in 0..3 {
            kinds.push(guest.call("free", json!({})).await.is_ok());
        }
        // Calls at the same time count too.
        let calls = vec![("free", vec![], json!({})); 2];
        kinds.extend(guest.gather(calls).await.iter().map(Result::is_ok));
        Ok(json!(kinds))
    });
    let options = MontyOptions {
        max_tool_calls: 2,
        ..with_tools(vec![tool.clone()])
    };
    let contents = execute(&provider(runtime, options).tool(), "code").await;
    assert_eq!(texts(&contents), ["[true, true, false, false, false]"]);
    assert_eq!(tool.call_count(), 2);
}

/// An interpreter that does not keep its limits.
struct Endless;

impl MontyRuntime for Endless {
    fn start(&self, _: Program) -> BoxFuture<'_, Result<Started, MontyError>> {
        Box::pin(std::future::pending())
    }
}

#[tokio::test(start_paused = true)]
async fn a_broken_interpreter_ends_after_its_time() {
    let start = tokio::time::Instant::now();
    let tool = provider(Arc::new(Endless), MontyOptions::default()).tool();
    let contents = execute(&tool, "while True: pass").await;
    let text = "The code ran longer than 60 seconds.";
    assert_eq!(errors(&contents)[0].error_details.as_deref(), Some(text));
    // 30 seconds of work, 30 seconds of sleep and 10 seconds more.
    assert_eq!(start.elapsed().as_secs(), 70);
}

#[tokio::test(start_paused = true)]
async fn the_time_of_a_tool_is_not_the_time_of_the_code() {
    let slow = Tool::with_schema("slow", "", no_arguments(), |_: JsonMap, _| async {
        tokio::time::sleep(Duration::from_secs(600)).await;
        "done"
    });
    let runtime = guest(|mut guest| async move { guest.call("slow", json!({})).await });
    let tool = provider(runtime, with_tools(vec![slow])).tool();
    assert_eq!(texts(&execute(&tool, "code").await), ["\"done\""]);
}

#[tokio::test]
async fn a_long_value_is_cut_between_letters() {
    let options = MontyOptions {
        max_value_letters: 4,
        ..MontyOptions::default()
    };
    let script = Script::steps([Step::Done("éééééé".into())]);
    let contents = execute(&provider(Arc::new(script), options).tool(), "code").await;
    assert_eq!(texts(&contents), ["\"ééé\n\n[value truncated]"]);
}

#[tokio::test]
async fn the_interpreter_gets_all_limits() {
    let script = Script::new([Play::Print("ok")]);
    let provider = provider(Arc::new(script.clone()), MontyOptions::default());
    execute(&provider.tool(), "code").await;
    let limits = script.last_limits();
    assert_eq!(limits, ResourceLimits::default());
    assert!(limits.max_feed_duration.is_some() && limits.max_memory.is_some());
    assert_eq!(provider.state()["resource_limits"]["max_suspensions"], 1000);
}

#[test]
fn an_old_file_is_no_result_when_the_first_look_was_incomplete() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        fs::write(folder.path().join(name), name).unwrap();
    }
    let mount = FileMount::new(folder.path(), "/work").unwrap();
    let mounts = [mount.with_mode(MountMode::ReadWrite)];
    let small = CaptureLimits {
        walk: WalkLimits {
            entries: 1,
            depth: 64,
        },
        ..CaptureLimits::default()
    };
    let before = MountStates::take(&mounts, &small);
    fs::write(folder.path().join("d"), "d").unwrap();
    let written = before.written(&mounts, &CaptureLimits::default());
    // Nobody can say which file is new.
    assert!(files(&written).is_empty());
    assert_eq!(texts(&written).len(), 1);
}

#[test]
fn debug_shows_no_property_of_the_program() {
    let secret = JsonMap::from_iter([("key".to_owned(), Value::from("s3cret"))]);
    let provider = idle(MontyOptions {
        additional_properties: secret,
        ..MontyOptions::default()
    });
    assert!(!format!("{provider:?}").contains("s3cret"));
}
