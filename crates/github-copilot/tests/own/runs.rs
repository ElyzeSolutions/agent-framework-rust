//! Runs that stop, and runs that meet each other.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponseUpdate, Error, ErrorKind, JsonMap};
use agent_framework_core::{AgentExt, Session, StopToken, Tool, ToolContext, ToolError};
use agent_framework_testkit::{in_time, tool};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::common::{FakeCopilot, Step, calls, delta, idle, message, message_of, stream};
use crate::endless;

fn done() -> Vec<Step> {
    vec![message("Done.").into(), idle().into()]
}

#[tokio::test]
async fn a_stop_ends_the_tool_and_the_work_of_copilot() {
    let (started, dropped) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let fake = FakeCopilot::new([vec![calls("1", "endless", &json!({})).into()], done()]);
    let tools = endless(&started, &dropped);
    let agent = fake.builder().tools(tools).build().unwrap();
    let (stop, session) = (StopToken::new(), Session::new());
    let run = tokio::spawn(agent.run("Hi").session(&session).stop(&stop).into_future());
    in_time(started.notified()).await;
    stop.stop("enough");
    let error = in_time(run).await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    in_time(dropped.notified()).await;
    // The next run of the conversation waits until Copilot has stopped.
    let answer = in_time(agent.run("Hi").session(&session)).await.unwrap();
    assert_eq!(answer.text(), "Done.");
    assert_eq!(fake.sent("session.abort").len(), 1);
    // The program is for all runs.
    assert_eq!((fake.commands().len(), fake.living()), (1, 1));
}

#[tokio::test]
async fn a_dropped_stream_stops_copilot() {
    let fake = FakeCopilot::new([
        vec![delta("Hel").into(), Step::Wait(Arc::default())],
        done(),
    ]);
    let agent = fake.agent();
    let session = Session::new();
    let mut parts = agent.run("Hi").session(&session).stream();
    in_time(parts.next()).await.unwrap().unwrap();
    drop(parts);
    fake.until(|fake| fake.sent("session.abort").len() == 1)
        .await;
    let answer = in_time(agent.run("Hi").session(&session)).await.unwrap();
    assert_eq!(answer.text(), "Done.");
}

/// Copilot does not answer to the question to stop. The next run does not wait for ever.
#[tokio::test(start_paused = true)]
async fn a_copilot_that_does_not_stop_holds_nobody() {
    let first = vec![delta("Hel").into(), Step::Wait(Arc::default())];
    let fake = FakeCopilot::new([first, done()]).silent("session.abort");
    let agent = fake.agent();
    let session = Session::new();
    let mut parts = agent.run("Hi").session(&session).stream();
    parts.next().await.unwrap().unwrap();
    drop(parts);
    let answer = agent.run("Hi").session(&session).await.unwrap();
    assert_eq!(answer.text(), "Done.");
}

#[tokio::test]
async fn a_run_that_stops_while_it_waits_for_another_leaves_no_trace() {
    let gate = Arc::new(Notify::new());
    let first = [Step::Wait(Arc::clone(&gate))].into_iter().chain(done());
    let fake = FakeCopilot::new([first.collect(), done()]);
    // Two agents with the same conversation, as in two requests to a server.
    let agents = [fake.agent(), fake.agent()];
    let session = || {
        let session = Session::new();
        session.set_service_id(Some("shared".into()));
        session
    };
    let one = tokio::spawn(agents[0].run("one").session(&session()).into_future());
    fake.until(|fake| fake.prompts().len() == 1).await;
    let stop = StopToken::new();
    let two = agents[1].run("two").session(&session()).stop(&stop);
    let two = tokio::spawn(two.into_future());
    let three = tokio::spawn(agents[1].run("three").session(&session()).into_future());
    tokio::task::yield_now().await;
    stop.stop("enough");
    let error = in_time(two).await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(fake.prompts(), ["one"]);
    gate.notify_one();
    in_time(one).await.unwrap().unwrap();
    in_time(three).await.unwrap().unwrap();
    assert_eq!(fake.prompts(), ["one", "three"]);
}

/// It would wait for the run that waits for it.
#[tokio::test]
async fn a_run_inside_of_a_tool_of_the_same_conversation_is_an_error() {
    let fake = FakeCopilot::new([
        vec![calls("1", "nested", &json!({})).into(), idle().into()],
        done(),
    ]);
    let inner = fake.agent();
    let run = move |_: JsonMap, context: ToolContext| {
        let inner = inner.clone();
        async move {
            let session = context.session.unwrap();
            let copy = Session::new();
            copy.set_service_id(session.service_id());
            let result = inner.run("Hi").session(&copy).await;
            let error = result.unwrap_err().to_string();
            // With a conversation of its own it can run.
            let answer = inner.run("Hi").await.unwrap();
            format!("{error} {}", answer.text())
        }
    };
    let nested = Tool::with_schema("nested", "", json!({ "type": "object" }), run);
    let agent = fake.builder().tools(nested).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    let answer = fake.answer("1")["textResultForLlm"].to_string();
    assert!(answer.contains("uses the same session"), "{answer}");
    assert!(answer.contains("Done."), "{answer}");
}

#[tokio::test]
async fn a_tool_that_is_not_safe_ends_the_run() {
    let abort = |_: JsonMap, _: ToolContext| {
        let error = Error::new(ErrorKind::MiddlewareFailure, "not safe");
        std::future::ready(Err::<String, _>(ToolError::Abort(error)))
    };
    let tool = Tool::with_schema("abort", "", json!({ "type": "object" }), abort);
    let fake = FakeCopilot::saying([
        calls("1", "abort", &json!({})).into(),
        Step::Wait(Arc::default()),
    ]);
    let agent = fake.builder().tools(tool).build().unwrap();
    let error = in_time(agent.run("Hi")).await.unwrap_err();
    assert_eq!(error.message(), "not safe");
    fake.until(|fake| fake.sent("session.abort").len() == 1)
        .await;
}

#[tokio::test]
async fn a_tool_that_panics_is_a_tool_that_failed() {
    let broken = tool("broken", &[], |arguments| arguments["nothing"].to_string());
    let mut turn: Vec<Step> = vec![calls("1", "broken", &json!({})).into()];
    turn.extend(done());
    let fake = FakeCopilot::new([turn]);
    let agent = fake.builder().tools(broken).build().unwrap();
    let answer = in_time(agent.run("Hi")).await.unwrap();
    assert_eq!(answer.text(), "Done.");
    assert_eq!(fake.answer("1")["resultType"], "failure");
}

/// 30 000 parts. Work that grows with the square of them would not end in time.
#[tokio::test]
async fn a_long_stream_is_read_in_time() {
    let parts = (0..30_000).map(|_| delta("word "));
    let fake = FakeCopilot::saying(parts.chain([idle()]));
    let (parts, answer) = in_time(stream(fake.agent().run("Hi"))).await.unwrap();
    assert_eq!(parts.len(), 30_000);
    assert_eq!(answer.text().len(), 150_000);
}

/// The parts of a message can be incomplete, and then the whole message has the rest.
#[tokio::test]
async fn a_whole_message_completes_its_parts() {
    let inner = |mut event: Value| {
        event["agentId"] = "helper".into();
        event
    };
    for (parts, whole, shown) in [
        (vec!["Hel"], "Hello", vec!["Hel", "lo"]),
        (vec!["Hel", "lo"], "Hello", vec!["Hel", "lo"]),
        (vec![], "Hello", vec!["Hello"]),
        // The parts say something else. The message counts.
        (vec!["Hol"], "Hello", vec!["Hol", "Hello"]),
    ] {
        let mut steps: Vec<Step> = parts.into_iter().map(|part| delta(part).into()).collect();
        // The same message two times says nothing new.
        steps.extend(
            [
                message(whole),
                message(whole),
                inner(message_of("message-2", "Mine.")),
            ]
            .map(Step::from),
        );
        steps.push(idle().into());
        let fake = FakeCopilot::new([steps]);
        let (parts, answer) = in_time(stream(fake.agent().run("Hi"))).await.unwrap();
        let texts: Vec<_> = parts.iter().map(AgentResponseUpdate::text).collect();
        assert_eq!(texts, shown);
        assert_eq!(answer.text(), whole);
    }
}

#[tokio::test]
async fn middleware_that_has_no_place_gives_one_warning() {
    let agent = FakeCopilot::new([done(), done()]).agent();
    agent_framework_testkit::check_left_out(&agent, &Session::new()).await;
}
