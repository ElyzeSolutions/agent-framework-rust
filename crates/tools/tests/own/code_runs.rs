//! Python code of the model: strange values, limits, and the end of everything that it started.

use std::path::Path;
use std::time::{Duration, Instant};

use agent_framework_core::types::{Error, JsonMap};
use agent_framework_core::{StopToken, Tool, ToolContext, ToolError};
use agent_framework_tools::code_act::{
    CodeActApproval, CodeActError, CodeActLimits, CodeActOptions, FileMount, ValidationOptions,
};
use serde_json::{Value, json};
use tempfile::tempdir;

use crate::code::{cause, function, output, run, unchecked};
use crate::processes::{id_in, is_alive, until};

/// Starts a program in a group of its own, writes its id into the file, and goes on with the rest.
fn with_job(file: &Path, rest: &str) -> String {
    let file = json!(file);
    format!(
        "import subprocess,time\n\
         job = subprocess.Popen(['sleep', '30'], start_new_session=True)\n\
         with open({file}, 'w') as file:\n    file.write(f'{{job.pid}}\\n')\n{rest}"
    )
}

fn limited(change: impl FnOnce(&mut CodeActLimits)) -> CodeActOptions {
    let mut options = unchecked();
    change(&mut options.limits);
    options
}

async fn ended(id: u32) {
    until("end of the job", || !is_alive(id)).await;
}

/// This is no sandbox, so a person decides unless the program says otherwise.
#[test]
fn each_run_of_local_code_needs_an_approval() {
    let usual = function(CodeActOptions::default());
    assert!(usual.spec().needs_approval);
    let chosen = CodeActOptions {
        approval: CodeActApproval::FromTools,
        ..CodeActOptions::default()
    };
    assert!(!function(chosen).spec().needs_approval);
}

#[tokio::test]
async fn numbers_keep_all_their_digits() {
    let text = output(unchecked(), "[2 ** 100, 0.1, 1e400]").await;
    assert_eq!(
        text,
        "result:\n[1267650600228229401496703205376,0.1,\"Infinity\"]"
    );
}

/// JSON knows none of these values. Without a repair, one of them costs the whole result.
#[tokio::test]
async fn values_that_json_does_not_know_are_texts() {
    let code = "nan = float('nan')\nprint('NaN \\ud800 é \\U0001f600')\n\
                {'NaN': nan, 'low': float('-inf'), 'text': '\"-Infinity\\\\ \\udc00\\ud83d\\ude00'}";
    let expected = "NaN \u{FFFD} é 😀\n\nresult:\n\
                    {\"NaN\":\"NaN\",\"low\":\"-Infinity\",\"text\":\"\\\"-Infinity\\\\ \u{FFFD}😀\"}";
    assert_eq!(output(unchecked(), code).await, expected);
}

/// The variables decide how Python reads its input. The code must arrive in every case.
#[tokio::test]
async fn letters_arrive_with_another_locale() {
    let options = CodeActOptions {
        environment: [("LC_ALL".into(), "en_US.ISO8859-1".into())].into(),
        ..CodeActOptions::default()
    };
    assert_eq!(output(options, "'é😀'").await, "result:\n\"é😀\"");
}

#[tokio::test]
async fn none_as_the_last_value_says_nothing() {
    let nothing = "Code executed successfully without output.";
    assert_eq!(output(unchecked(), "None").await, nothing);
    assert_eq!(output(unchecked(), "result = 3").await, nothing);
}

#[tokio::test]
async fn an_exception_of_the_code_is_in_the_error() {
    let error = run(&function(unchecked()), "raise ValueError('bad')").await;
    let error = error.unwrap_err();
    assert!(
        matches!(cause(&error), CodeActError::Failed(text) if text.starts_with("ValueError: bad\nTraceback"))
    );
}

#[tokio::test]
async fn code_without_a_letter_does_not_start() {
    for code in ["", " \n"] {
        let error = run(&function(unchecked()), code).await.unwrap_err();
        assert!(matches!(error, ToolError::InvalidArguments(_)), "{error:?}");
    }
}

#[tokio::test]
async fn a_program_that_ends_early_has_no_result() {
    let code = "import os,sys\nsys.__stderr__.write('gone')\nsys.__stderr__.flush()\nos._exit(3)";
    let error = run(&function(unchecked()), code).await.unwrap_err();
    assert!(matches!(cause(&error), CodeActError::NoResult(text) if text == "gone"));
}

/// With the check, the code cannot reach the pipe. Without it, a wrong line must not fill the error.
#[tokio::test]
async fn a_wrong_message_is_an_error_with_its_start_only() {
    let code = "import sys\nsys.__stdout__.write('x' * 100000 + '\\n')\nsys.__stdout__.flush()";
    let error = run(&function(unchecked()), code).await.unwrap_err();
    assert!(matches!(cause(&error), CodeActError::Message(text) if text.len() == 500));
}

#[tokio::test]
async fn a_line_without_an_end_stops_at_its_limit() {
    let code = "import sys\nwhile True:\n    sys.__stdout__.write('x' * 100000)";
    let options = limited(|limits| {
        (limits.stdout, limits.stderr, limits.result) = (10, 10, 1000);
    });
    let error = run(&function(options), code).await.unwrap_err();
    assert!(matches!(cause(&error), CodeActError::TooLong(1000)));
}

/// Nobody shows the error output of the program here, but a full pipe would stop it.
#[tokio::test]
async fn a_long_error_output_does_not_stop_the_code() {
    let code = "import sys\nsys.__stderr__.write('x' * 5000000)\n1";
    assert_eq!(output(unchecked(), code).await, "result:\n1");
}

/// Python counts letters.
#[tokio::test]
async fn limits_count_bytes() {
    let options = limited(|limits| (limits.stdout, limits.stderr) = (5, 3));
    let code = "import sys\nprint('éééé', end='')\nprint('abc', end='', file=sys.stderr)";
    assert_eq!(
        output(options, code).await,
        "éé\n[stdout truncated]\nstderr:\nabc"
    );
}

/// In .NET the outputs count for the limit of the value, so a full output was always an error.
#[tokio::test]
async fn only_the_value_counts_for_its_limit() {
    let code = "print('x' * 200, end='')\n'y' * 90";
    let options = |result| limited(|limits| (limits.stdout, limits.result) = (100, result));
    let text = output(options(100), code).await;
    assert!(text.contains("[stdout truncated]\nresult:\n\"yyy"));
    let error = run(&function(options(50)), code).await.unwrap_err();
    assert!(matches!(cause(&error), CodeActError::TooLong(50)));
}

#[tokio::test]
async fn code_that_takes_too_long_ends_with_everything() {
    let folder = tempdir().unwrap();
    let file = folder.path().join("job");
    let options = limited(|limits| limits.timeout = Duration::from_secs(2));
    let start = Instant::now();
    let code = with_job(&file, "while True:\n    pass");
    let error = run(&function(options), &code).await.unwrap_err();
    assert_eq!(error_text(&error), "Generated code exceeded 2 seconds.");
    assert!(start.elapsed() < Duration::from_secs(10));
    assert!(!is_alive(id_in(&file).await));
}

fn error_text(error: &ToolError) -> String {
    cause(error).to_string()
}

#[tokio::test]
async fn a_dropped_run_ends_with_everything() {
    let folder = tempdir().unwrap();
    let file = folder.path().join("job");
    let tool = function(unchecked());
    let code = with_job(&file, "time.sleep(30)");
    let id = tokio::select! {
        result = run(&tool, &code) => panic!("{result:?}"),
        id = id_in(&file) => id,
    };
    ended(id).await;
}

#[tokio::test]
async fn a_stopped_run_ends_with_everything() {
    let folder = tempdir().unwrap();
    let file = folder.path().join("job");
    let stop = StopToken::new();
    let context = ToolContext {
        stop: stop.clone(),
        ..ToolContext::default()
    };
    let mut arguments = JsonMap::new();
    let code = with_job(&file, "time.sleep(30)");
    arguments.insert("code".to_owned(), code.into());
    let tool = function(unchecked());
    let stopping = async {
        let id = id_in(&file).await;
        stop.stop("enough");
        id
    };
    let (result, id) = tokio::join!(tool.invoke(arguments, context), stopping);
    assert!(matches!(result, Err(ToolError::Failed(_))));
    ended(id).await;
}

#[tokio::test]
async fn nothing_stays_after_a_result() {
    let folder = tempdir().unwrap();
    let file = folder.path().join("job");
    let text = output(unchecked(), &with_job(&file, "1")).await;
    assert_eq!(text, "result:\n1");
    assert!(!is_alive(id_in(&file).await));
}

/// Python ends the open tasks of the code after its last line.
#[tokio::test]
async fn a_file_that_a_task_writes_at_its_end_comes_back() {
    let folder = tempdir().unwrap();
    let path = json!(folder.path().join("late.txt"));
    let code = format!(
        "import asyncio\nasync def late():\n    try:\n        await asyncio.sleep(30)\n    \
         finally:\n        with open({path}, 'w') as file:\n            file.write('late')\n\
         task = asyncio.create_task(late())\nawait asyncio.sleep(0)"
    );
    let options = CodeActOptions {
        file_mounts: vec![FileMount::new(folder.path(), "/output").unwrap()],
        ..unchecked()
    };
    let contents = run(&function(options), &code).await.unwrap();
    let [file] = contents.as_slice() else {
        panic!("{contents:?}");
    };
    assert_eq!(file.additional_properties["path"], "/output/late.txt");
}

#[tokio::test]
async fn a_run_that_is_dropped_during_the_check_ends_the_check() {
    let folder = tempdir().unwrap();
    let file = folder.path().join("check");
    let script = folder.path().join("check.py");
    let text = format!(
        "import os,time\nwith open({}, 'w') as file:\n    file.write(f'{{os.getpid()}}\\n')\ntime.sleep(30)",
        json!(file)
    );
    std::fs::write(&script, text).unwrap();
    let options = CodeActOptions {
        validation: Some(ValidationOptions {
            script: Some(script),
            ..ValidationOptions::default()
        }),
        ..CodeActOptions::default()
    };
    let tool = function(options);
    let id = tokio::select! {
        result = run(&tool, "1") => panic!("{result:?}"),
        id = id_in(&file) => id,
    };
    ended(id).await;
}

fn add() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {"a": {"type": "integer"}, "b": {"type": "integer"}},
        "required": ["a", "b"],
    });
    Tool::with_schema("add", "", schema, async |numbers: Value, _| {
        numbers["a"].as_i64().unwrap() + numbers["b"].as_i64().unwrap()
    })
}

fn with_tool(tool: Tool) -> CodeActOptions {
    CodeActOptions {
        tools: vec![tool],
        ..CodeActOptions::default()
    }
}

#[tokio::test]
async fn two_runs_at_once_do_not_mix_their_tools() {
    let tool = function(with_tool(add()));
    let code = |start: u32| {
        format!(
            "import asyncio\nsum(await asyncio.gather(*[add(a={start}, b=i) for i in range(20)]))"
        )
    };
    let (one, two) = (code(0), code(100));
    let (one, two) = tokio::join!(run(&tool, &one), run(&tool, &two));
    assert_eq!(one.unwrap()[0].as_text(), Some("result:\n190"));
    assert_eq!(two.unwrap()[0].as_text(), Some("result:\n2190"));
}

/// The text names the place and no value, so the model can do better.
#[tokio::test]
async fn wrong_arguments_say_what_is_wrong() {
    let code = "try:\n    await add(a=1)\nexcept Exception as exc:\n    print(exc)";
    let text = output(with_tool(add()), code).await;
    assert!(text.starts_with("ValueError: Argument 'b'"), "{text}");
}

/// The code must not catch an error that says that it is not safe to go on.
#[tokio::test]
async fn an_error_that_stops_the_run_stops_the_code() {
    let schema = json!({"type": "object", "properties": {}});
    let abort = Tool::with_schema("abort", "", schema, async |_: Value, _| {
        Err::<String, _>(ToolError::Abort(Error::other("unsafe")))
    });
    let code = "try:\n    await abort()\nexcept Exception:\n    pass";
    let error = run(&function(with_tool(abort)), code).await.unwrap_err();
    assert!(matches!(error, ToolError::Abort(_)), "{error:?}");
}
