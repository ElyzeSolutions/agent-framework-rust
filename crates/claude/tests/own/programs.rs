//! Programs that stop in the middle, and runs that do.

use std::sync::Arc;

use agent_framework_claude::{ClaudeOptions, Hook, PermissionAnswer};
use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_core::{AgentExt, Session, StopToken, Tool, ToolContext, ToolError};
use agent_framework_testkit::in_time;
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::fake::{
    FakeClaude, Script, asks, calls, options, result, result_text, text_delta, turn,
};

/// Waits until no program lives.
async fn all_ended(fake: &FakeClaude) {
    let ended = async {
        while fake.living() > 0 {
            tokio::task::yield_now().await;
        }
    };
    in_time(ended).await;
}

/// A tool that says when it runs and never ends.
fn endless(started: &Arc<Notify>) -> Tool {
    let started = Arc::clone(started);
    let run = move |_: JsonMap, _: ToolContext| {
        started.notify_one();
        std::future::pending::<String>()
    };
    Tool::with_schema("endless", "", json!({ "type": "object" }), run)
}

#[tokio::test]
async fn a_program_that_ends_in_the_middle_is_an_error() {
    let fake = FakeClaude::default().then(Script::new([vec![text_delta("Hel")]]).exit_code(3));
    let error = in_time(fake.agent().run("Hi")).await.unwrap_err();
    assert_eq!(error.message(), "Command failed with exit code 3");
    all_ended(&fake).await;
    // It ended by itself.
    assert_eq!(fake.asked_to_end(), 0);
}

#[tokio::test]
async fn a_stop_ends_the_program_and_the_tool() {
    let started = Arc::new(Notify::new());
    let fake = FakeClaude::saying([calls("q-1", "endless", &json!({}))]);
    let agent = fake.builder().tools(endless(&started)).build().unwrap();
    let (stop, session) = (StopToken::new(), Session::new());
    let run = tokio::spawn(agent.run("Hi").session(&session).stop(&stop).into_future());
    in_time(started.notified()).await;
    // The session is busy.
    let second = in_time(agent.run("Hi").session(&session))
        .await
        .unwrap_err();
    assert_eq!(second.kind(), ErrorKind::AgentInvalidRequest);
    stop.stop("enough");
    assert_eq!(
        in_time(run).await.unwrap().unwrap_err().kind(),
        ErrorKind::Cancelled
    );
    all_ended(&fake).await;
    assert!(session.begin_run().is_ok());
}

#[tokio::test]
async fn a_dropped_stream_ends_the_program() {
    let fake = FakeClaude::saying([text_delta("Hel"), json!("x")]);
    let mut stream = fake.agent().run("Hi").stream();
    in_time(stream.next()).await.unwrap().unwrap();
    drop(stream);
    all_ended(&fake).await;
}

#[tokio::test]
async fn a_program_of_the_caller_is_new_after_a_stop() {
    let started = Arc::new(Notify::new());
    let fake = FakeClaude::default()
        .then(Script::new([
            turn("One.", "s-1"),
            vec![calls("q-1", "endless", &json!({}))],
        ]))
        .then(Script::new([turn("Three.", "s-1")]));
    let client = fake.client().tools(endless(&started));
    let agent = fake.builder().client(client.clone()).build().unwrap();
    let session = Session::new();
    in_time(agent.run("one").session(&session)).await.unwrap();
    let run = tokio::spawn(agent.run("two").session(&session).into_future());
    in_time(started.notified()).await;
    run.abort();
    let _ = run.await;

    // It does not read the rest of the old answer.
    let answer = in_time(agent.run("three").session(&session)).await.unwrap();
    assert_eq!(answer.text(), "Three.");
    assert!(
        fake.commands()[1]
            .arguments
            .contains(&"--resume=s-1".to_owned())
    );
    client.disconnect().await;
    all_ended(&fake).await;
}

#[tokio::test]
async fn a_question_that_the_program_takes_back_stops_its_tool() {
    let started = Arc::new(Notify::new());
    let fake = FakeClaude::saying(turn("Done.", "s-1"));
    // The fake waits after a question, so the text form of it goes out as a plain line.
    let question = calls("q-1", "endless", &json!({})).to_string();
    let cancel = json!({ "type": "control_cancel_request", "request_id": "q-1" });
    let mut messages = vec![Value::from(question), cancel];
    messages.extend(turn("Done.", "s-1"));
    let fake = fake.then(Script::new([messages]));
    let agent = fake.builder().tools(endless(&started)).build().unwrap();
    in_time(agent.run("one")).await.unwrap();
    assert_eq!(in_time(agent.run("two")).await.unwrap().text(), "Done.");
    assert_eq!(fake.answers().len(), 0);
}

#[tokio::test]
async fn a_tool_that_is_not_safe_ends_the_run() {
    let abort = |_: JsonMap, _: ToolContext| {
        let error =
            agent_framework_core::types::Error::new(ErrorKind::MiddlewareFailure, "not safe");
        std::future::ready(Err::<String, _>(ToolError::Abort(error)))
    };
    let tool = Tool::with_schema("abort", "", json!({ "type": "object" }), abort);
    let mut messages = vec![calls("q-1", "abort", &json!({}))];
    messages.extend(turn("Done.", "s-1"));
    let fake = FakeClaude::saying(messages);
    let agent = fake.builder().tools(tool).build().unwrap();
    let error = in_time(agent.run("Hi")).await.unwrap_err();
    assert_eq!(error.message(), "not safe");
    all_ended(&fake).await;
}

#[tokio::test]
async fn the_functions_of_the_program_answer() {
    let hook = json!({ "subtype": "hook_callback", "callback_id": "hook_0", "input": { "a": 1 } });
    let question = json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "ls" }, "title": "May I?" });
    let fake = FakeClaude::saying([
        asks("q-1", &hook),
        asks("q-2", &question),
        asks("q-3", &json!({ "subtype": "news" })),
        calls("q-4", "nobody", &json!({})),
        result("s-1", &json!({})),
    ]);
    let agent = fake
        .builder()
        .hook(Hook::new("PostToolUse", async |input: JsonMap| Ok(input)).matcher("Bash"))
        .can_use_tool(async |question| {
            assert_eq!(question.details["title"], "May I?");
            Ok(PermissionAnswer::Allow { input: None })
        });
    in_time(agent.build().unwrap().run("Hi")).await.unwrap();
    let hooks = &fake.requests("initialize")[0]["hooks"];
    assert_eq!(
        *hooks,
        json!({ "PostToolUse": [{ "matcher": "Bash", "hookCallbackIds": ["hook_0"] }] })
    );
    let answers = fake.answers();
    assert_eq!(answers[0]["response"], json!({ "a": 1 }));
    assert_eq!(
        answers[1]["response"],
        json!({ "behavior": "allow", "updatedInput": { "command": "ls" } })
    );
    assert_eq!(answers[2]["subtype"], "error");
    assert_eq!(result_text(&answers[3]), "Tool 'nobody' not found");
}

#[tokio::test]
async fn strange_lines_do_not_end_a_run() {
    let mut messages = vec![
        json!("Welcome!"),
        json!(""),
        json!({ "type": "news" }),
        json!({ "type": "control_response" }),
    ];
    messages.extend(turn("Done.", "s-1"));
    let fake = FakeClaude::saying(messages);
    assert_eq!(
        in_time(fake.agent().run("Hi")).await.unwrap().text(),
        "Done."
    );
}

#[tokio::test]
async fn a_line_has_a_limit() {
    let small = ClaudeOptions {
        line_limit: 5000,
        ..options()
    };
    let run = async |length: usize| {
        let fake = FakeClaude::saying(turn(&"a".repeat(length), "s-1"));
        let agent = fake.builder().options(small.clone()).build().unwrap();
        let answer = in_time(agent.run("Hi")).await;
        all_ended(&fake).await;
        answer
    };
    assert_eq!(run(4000).await.unwrap().text().len(), 4000);
    let error = run(6000).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
    assert!(
        error.message().contains("longer than 5000 bytes"),
        "{error}"
    );
}

/// Both sides write more than a pipe holds.
#[tokio::test]
async fn long_messages_in_both_directions_do_not_block() {
    let long = "a".repeat(300_000);
    let fake = FakeClaude::saying(turn(&long, "s-1"));
    let answer = in_time(fake.agent().run(long.as_str())).await.unwrap();
    assert_eq!(answer.text(), long);
    assert_eq!(fake.prompts(), [long]);
}

#[tokio::test]
#[ignore = "F3: clean EOF before a result accepts a partial Claude answer"]
async fn review_clean_exit_without_result_is_incomplete() {
    let fake = FakeClaude::default().then(Script::new([vec![text_delta("Hel")]]).exit_code(0));
    let mut stream = fake.agent().run("Hi").stream();
    assert_eq!(in_time(stream.next()).await.unwrap().unwrap().text(), "Hel");
    assert!(
        in_time(stream.finish()).await.is_err(),
        "accepted partial answer"
    );
}
