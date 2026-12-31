//! Code that wants to do harm.

use std::fs;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolContext, ToolError};
use agent_framework_hyperlight::parts::{Input, Report, contents};
use agent_framework_hyperlight::{
    AllowedDomain, FileMount, HyperlightError, HyperlightLimits, HyperlightOptions, SandboxError,
};
use serde_json::{Value, json};

use crate::common::{
    Fake, compute, details, errors, eventually, execute, provider, raised, said, texts,
    try_execute, turn_of, with_time, with_tools,
};

fn with_limits(change: impl FnOnce(&mut HyperlightLimits)) -> HyperlightOptions {
    let mut options = with_tools(vec![compute()]);
    change(&mut options.limits);
    options
}

/// There is no other way for the code when a sandbox is missing.
#[tokio::test]
async fn a_missing_sandbox_is_an_error() {
    let secret = "no hypervisor below /home/someone";
    for detailed_errors in [false, true] {
        let error = SandboxError::Unavailable(secret.to_owned());
        let fake = Fake::new(|_, _| Ok(said("ran"))).breaking("start", error);
        let options = HyperlightOptions {
            detailed_errors,
            ..HyperlightOptions::default()
        };
        let tool = provider(&fake.sandboxes(), options).tool();
        let answer = execute(&tool, "print(1)").await;
        let text = details(&answer).unwrap();
        assert!(text.starts_with("Hyperlight is not available, so the code did not run"));
        assert_eq!(text.contains(secret), detailed_errors);
        assert_eq!(fake.codes(), [""; 0]);
    }
}

/// After the last call that is allowed, the code gets an error for each one.
#[tokio::test]
async fn the_calls_of_tools_have_a_limit() {
    let results = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&results);
    let fake = Fake::new(move |stage, _| {
        for _ in 0..5 {
            let result = stage.call("compute", json!({"a": 1, "b": 2}));
            seen.lock().unwrap().push(result.is_ok());
        }
        Ok(said("end"))
    });
    let tool = provider(
        &fake.sandboxes(),
        with_limits(|limits| limits.max_tool_calls = 3),
    )
    .tool();
    for _ in 0..2 {
        execute(&tool, "code").await;
        let results = std::mem::take(&mut *results.lock().unwrap());
        assert_eq!(results, [true, true, true, false, false]);
    }
}

/// The code can only call what the program gave it.
#[tokio::test]
async fn an_unknown_tool_is_an_error_for_the_code() {
    let fake = Fake::new(|stage, _| match stage.call("os.system", json!({"a": 1})) {
        Ok(_) => Ok(said("harm")),
        Err(error) => Ok(raised(error.message)),
    });
    let options = HyperlightOptions {
        detailed_errors: true,
        ..with_tools(vec![compute()])
    };
    let answer = execute(&provider(&fake.sandboxes(), options).tool(), "code").await;
    assert!(details(&answer).unwrap().contains("os.system"));
}

#[tokio::test]
async fn printed_text_has_a_limit_in_letters() {
    let fake = Fake::new(|_, code| {
        let text = "é".repeat(100);
        Ok(match code {
            "fail" => raised(text),
            _ => said(text),
        })
    });
    let mut options = with_limits(|limits| limits.max_printed_letters = 10);
    options.detailed_errors = true;
    let tool = provider(&fake.sandboxes(), options).tool();
    let letters = "é".repeat(10);
    let answer = execute(&tool, "print").await;
    assert_eq!(texts(&answer), [format!("{letters}\n\n[stdout truncated]")]);
    let answer = execute(&tool, "fail").await;
    let expected = format!("{letters}\n\n[stderr truncated]");
    assert_eq!(details(&answer), Some(expected.as_str()));
}

#[test]
fn the_text_of_a_failure_is_hidden_and_the_printed_text_is_not() {
    let report = |stderr: &str| {
        let mut result = raised(stderr);
        result.stdout = "a\r\nb".to_owned();
        Report {
            result,
            files: Ok(Vec::new()),
        }
    };
    let hidden = contents(report("secret"), false, 100);
    assert_eq!((texts(&hidden), details(&hidden)), (vec!["a\nb"], None));
    let shown = contents(report("secret"), true, 100);
    assert_eq!(details(&shown), Some("secret"));
    let nothing = contents(report(""), true, 100);
    assert_eq!(details(&nothing), Some("Unknown sandbox error"));
}

/// Errors that the code printed belong to a good run too.
#[test]
fn printed_errors_of_a_good_run_come_after_the_files() {
    let mut result = said("out");
    result.stderr = "warning".to_owned();
    let files = Ok(vec!["file".into()]);
    let answer = contents(Report { result, files }, false, 100);
    assert_eq!(texts(&answer), ["out", "file", "warning"]);
    assert_eq!(errors(&answer).len(), 0);
}

/// The files for the code are read before it runs, so their size must have a limit.
#[tokio::test]
async fn too_many_bytes_for_the_code_are_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("large.bin");
    fs::write(&file, "12345").unwrap();
    let mount = FileMount::new(&file, "large.bin").unwrap();
    let size = |most| Input::scan(Some(folder.path()), std::slice::from_ref(&mount), most);
    size(10).unwrap();
    let error = size(9).unwrap_err();
    assert!(matches!(&error, HyperlightError::Input(text) if text.contains("the limit is 9")));

    let fake = Fake::new(|_, _| Ok(said("ran")));
    let mut options = with_limits(|limits| limits.max_input_bytes = 4);
    options.file_mounts = vec![mount];
    let answer = execute(&provider(&fake.sandboxes(), options).tool(), "code").await;
    assert_eq!(details(&answer), Some("Code execution failed."));
    assert!(fake.setups().is_empty());
}

/// The more exact mount wins, in any order.
#[test]
fn a_file_mounted_into_a_mounted_folder_wins() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("a.txt"), "folder").unwrap();
    let other = tempfile::tempdir().unwrap();
    let file = other.path().join("b.txt");
    fs::write(&file, "file").unwrap();
    let whole = FileMount::new(folder.path(), "data").unwrap();
    let exact = FileMount::new(&file, "data/a.txt").unwrap();
    for mounts in [[whole.clone(), exact.clone()], [exact, whole]] {
        let target = tempfile::tempdir().unwrap();
        let input = Input::scan(None, &mounts, 1000).unwrap();
        input.copy_to(target.path()).unwrap();
        let text = fs::read_to_string(target.path().join("data/a.txt"));
        assert_eq!(text.unwrap(), "file");
    }
}

/// The model reads the names, so nobody can put sentences into them.
#[test]
fn names_for_the_model_have_no_strange_letters() {
    for target in ["a b", "a`b", "a\nb", "user:password@host", "a\"b"] {
        AllowedDomain::new(target).unwrap_err();
    }
    for path in ["a\nb", "a\u{7}"] {
        FileMount::new("Cargo.toml", path).unwrap_err();
    }
}

/// A secret of the program is in no text for the log.
#[test]
fn debug_shows_no_property_of_the_tool() {
    let sandboxes = Fake::new(|_, _| Ok(said(""))).sandboxes();
    let options = HyperlightOptions {
        additional_properties: JsonMap::from_iter([("key".to_owned(), "secret".into())]),
        ..HyperlightOptions::default()
    };
    let text = format!("{:?}", provider(&sandboxes, options));
    assert!(!text.contains("secret"), "{text}");
}

/// A stop of the whole run also stops the code.
#[tokio::test]
async fn a_stop_ends_the_code() {
    let fake = Fake::new(|stage, code| match code {
        "loop" => Err(stage.wait_for_kill()),
        _ => Ok(said("next")),
    });
    let options = with_time(15_000, HyperlightOptions::default());
    let tool = provider(&fake.sandboxes(), options).tool();
    let context = ToolContext::default();
    let run = try_execute(&tool, "loop", context.clone());
    let stop = async {
        eventually(|| !fake.codes().is_empty()).await;
        context.stop.stop("enough");
    };
    let (result, ()) = tokio::join!(run, stop);
    assert!(matches!(result, Err(ToolError::Failed(_))), "{result:?}");
    assert_eq!(texts(&execute(&tool, "next").await), ["next"]);
    assert_eq!((fake.setups().len(), fake.kills()), (1, 1));
}

/// Of a run that is over, no late call reaches a tool.
#[tokio::test]
async fn a_call_after_the_end_reaches_no_tool() {
    let hosts = Arc::new(Mutex::new(None));
    let kept = Arc::clone(&hosts);
    let fake = Fake::new(move |stage, _| {
        *kept.lock().unwrap() = Some(stage.setup.host.clone());
        Ok(said("end"))
    });
    let tool: Tool = compute();
    let run_tool = provider(&fake.sandboxes(), with_tools(vec![tool.clone()])).tool();
    execute(&run_tool, "code").await;
    let host = hosts.lock().unwrap().take().unwrap();
    let error = host.call("compute", json!({"a": 1, "b": 2})).unwrap_err();
    assert_eq!(error.message, "The run has ended.");
    assert_eq!(tool.call_count(), 0);
}

/// The settings of a run are in the session, but no secret and no tool.
#[tokio::test]
async fn the_state_is_json_with_all_limits() {
    let sandboxes = Fake::new(|_, _| Ok(said(""))).sandboxes();
    let turn = turn_of(&provider(&sandboxes, with_tools(vec![compute()]))).await;
    let state: Value = turn.session.get("hyperlight_codeact").unwrap().unwrap();
    assert_eq!(state["backend"], "wasm");
    assert_eq!(state["module"], "python_guest.path");
    assert_eq!(state["max_tool_calls"], 1000);
    assert_eq!(state["max_printed_letters"], 65_536);
    assert_eq!(state["execution_timeout_seconds"], 30.0);
    assert_eq!(state["filesystem_enabled"], false);
    assert_eq!(state["network_enabled"], false);
}
