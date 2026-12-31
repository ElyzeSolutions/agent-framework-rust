//! Messages that wait in a session and go out with the next model call.

use std::collections::BTreeSet;
use std::sync::{Arc, Barrier};

use agent_framework_core::types::{Content, JsonMap, Message, UsageDetails};
use agent_framework_core::{ChatRequest, Session, Tool};
use agent_framework_engine::{SessionInbox, enqueue_messages, pending_messages};
use agent_framework_testkit::{
    FakeClient, Play, Played, Reply, answer, options, results, say, tool, update,
};
use serde_json::json;

fn texts(request: &ChatRequest) -> Vec<String> {
    request.messages.visible().map(Message::text).collect()
}

fn my_tool() -> Tool {
    tool("myTool", &[], |_| "tool result".to_owned())
}

async fn run(client: &FakeClient, session: &Session, is_streamed: bool) -> Played {
    let inbox = SessionInbox::new(session);
    let play = Play::new(client, options(&[my_tool()]))
        .session(session)
        .config(|config| config.limits.model_calls = 10)
        .request(|request| request.late_messages = Some(Arc::new(inbox)));
    play.run(is_streamed).await
}

/// The model calls a tool, and a message arrives at the same time.
fn calls_and_queues(session: &Session) -> Reply {
    let session = session.clone();
    Reply::decide(move |_| {
        enqueue_messages(&session, "injected").unwrap();
        answer(vec![Content::function_call(
            "call1",
            "myTool",
            JsonMap::new(),
        )])
    })
}

#[tokio::test]
async fn run_async_does_not_loop_internally_when_actionable_fcc_present_async() {
    let session = Session::new();
    let client = FakeClient::new([calls_and_queues(&session)]).then(say("final"));
    let played = run(&client, &session, false).await;
    assert_eq!(played.response().messages.last().unwrap().text(), "final");
    let [_, second] = client.requests().try_into().unwrap();
    assert_eq!(
        results(second.messages.visible()),
        [("call1", "tool result")]
    );
    assert_eq!(texts(&second).last().unwrap(), "injected");
}

/// In .NET the message is left over after the first run. Here a run takes all messages that arrive in time, so the test puts one in the
/// session after the run.
#[tokio::test]
async fn run_async_delivers_injected_messages_after_session_serialization_round_trip_async() {
    let session = Session::new();
    run(&FakeClient::default(), &session, false).await;
    enqueue_messages(&session, "injected before serialization").unwrap();
    let saved = json!(session).to_string();
    let loaded: Session = serde_json::from_str(&saved).unwrap();
    let client = FakeClient::default();
    for _ in 0..2 {
        assert!(run(&client, &loaded, false).await.end.is_ok());
    }
    let [first, second] = client.requests().try_into().unwrap();
    assert_eq!(texts(&first), ["hello", "injected before serialization"]);
    assert_eq!(texts(&second), ["hello"]);
}

#[test]
fn enqueue_messages_concurrent_enqueues_does_not_lose_messages_async() {
    const THREADS: usize = 16;
    const MESSAGES: usize = 100;
    let session = Session::new();
    let start = Barrier::new(THREADS);
    std::thread::scope(|scope| {
        for thread in 0..THREADS {
            let (session, start) = (&session, &start);
            scope.spawn(move || {
                start.wait();
                for index in 0..MESSAGES {
                    enqueue_messages(session, format!("{thread}-{index}")).unwrap();
                }
            });
        }
    });
    let pending = pending_messages(&session).unwrap();
    let texts: BTreeSet<String> = pending.iter().map(Message::text).collect();
    assert_eq!((pending.len(), texts.len()), (1600, THREADS * MESSAGES));
}

#[tokio::test]
async fn run_streaming_async_loops_internally_surfaces_usage_from_every_iteration_async() {
    let session = Session::new();
    let calls = [(1, [2, 3, 5]), (2, [11, 5, 16]), (3, [29, 7, 36])];
    let client = FakeClient::new(calls.map(|(call, [input, output, total])| {
        let session = session.clone();
        Reply::decide(move |_| {
            if call < 3 {
                enqueue_messages(&session, format!("injected {call}")).unwrap();
            }
            let usage: UsageDetails = serde_json::from_value(json!({
                "input_token_count": input,
                "output_token_count": output,
                "total_token_count": total,
            }))
            .unwrap();
            vec![
                update(vec![Content::text(format!("response {call}"))]),
                update(vec![Content::usage(usage)]),
            ]
        })
    }));
    let played = run(&client, &session, true).await;
    assert_eq!(client.calls(), 3);
    let usage = json!(played.response().usage_details);
    assert_eq!(usage["input_token_count"], 42);
    assert_eq!(usage["output_token_count"], 15);
    assert_eq!(usage["total_token_count"], 57);
}
