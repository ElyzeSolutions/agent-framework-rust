//! Late messages, repeated texts and tokens in a conversation that the service keeps.

use std::sync::Arc;

use agent_framework_core::types::{ContinuationToken, Message};
use agent_framework_core::{ChatRequest, History, Session};
use agent_framework_testkit::{
    FakeClient, Fault, Inbox, Reply, TestAgent, describe, recorded, recorded_results, reloaded, say,
};
use serde_json::json;

use super::{Broken, call, calls_on, gives, held, read_until, storing, with_conversation};

fn sent(request: &ChatRequest) -> Vec<String> {
    describe(request.messages.visible())
}

/// An agent whose tool puts a message into the inbox while it runs.
fn with_late_message(client: &FakeClient) -> TestAgent {
    let inbox = Inbox::new();
    let source = inbox.clone();
    let slow = agent_framework_testkit::tool("slow", &[], move |_| {
        inbox.put("m1", Message::user("also this"));
        "ok".to_owned()
    });
    let mut agent = TestAgent::new(client, &[slow]);
    agent.late_messages = Some(Arc::new(source));
    agent
}

/// The source forgets a message that the run took. When the model fails then, the service gets it with the results.
#[tokio::test]
async fn a_late_message_goes_to_the_service_with_the_results() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            calls_on(Some("resp_1"), vec![call("1", "slow")]),
            with_conversation(say("ok"), "resp_2"),
        ]));
        let agent = with_late_message(&client).chat(Fault::at([2]));
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_eq!(failed.end.unwrap_err().to_string(), "model down");
        let expected = ["tool:function_result:1", "user:text:also this"];
        assert_eq!(sent(&client.requests()[1]), expected);
        assert_eq!(session.service_id(), Some(json!("resp_2")));
        assert_eq!(recorded(&session), []);
    }
}

#[tokio::test]
async fn a_late_message_waits_for_the_next_run_when_the_service_is_down() {
    let client = storing(FakeClient::new([
        calls_on(Some("resp_1"), vec![call("1", "slow")]),
        with_conversation(say("ok"), "resp_2"),
    ]));
    let agent = with_late_message(&client).chat(Fault::at([2, 3]));
    let session = Session::new();
    assert!(agent.run(&session, ["go"], false).await.end.is_err());
    let session = reloaded(&session);
    let next = TestAgent::new(&client, &[]);
    next.run(&session, ["next"], false).await.end.unwrap();
    let expected = [
        "tool:function_result:1",
        "user:text:also this",
        "user:text:next",
    ];
    assert_eq!(sent(&client.requests()[1]), expected);
    assert_eq!(recorded(&session), []);
}

#[tokio::test]
async fn a_late_message_is_not_lost_when_the_reader_leaves_a_service() {
    let inbox = Inbox::new();
    let (slow, end) = held("slow", "ok");
    let client = storing(FakeClient::new([
        Reply::from(calls_on(Some("resp_1"), vec![call("1", "slow")])),
        Reply::Silent(Vec::new()),
        with_conversation(say("ok"), "resp_2").into(),
    ]));
    let mut agent = TestAgent::new(&client, &[slow]);
    agent.late_messages = Some(Arc::new(inbox.clone()));
    let session = Session::new();
    let input = vec![Message::user("go")];
    let mut stream = agent.open(&session, input).await.unwrap();
    read_until(&mut stream, || client.calls() == 1).await;
    inbox.put("m1", Message::user("also this"));
    end.notify_one();
    read_until(&mut stream, || client.calls() == 2).await;
    drop(stream);
    let session = reloaded(&session);
    let next = TestAgent::new(&client, &[]);
    next.run(&session, ["next"], false).await.end.unwrap();
    let expected = [
        "tool:function_result:1",
        "user:text:also this",
        "user:text:next",
    ];
    assert_eq!(sent(&client.requests()[2]), expected);
}

/// The person says the same text in two runs after an error. Python drops the second one, and the service gets an empty request.
#[tokio::test]
async fn a_text_that_comes_again_reaches_the_service() {
    let client = storing(FakeClient::new([
        calls_on(Some("resp_1"), vec![call("1", "lookup")]),
        calls_on(Some("resp_2"), vec![call("2", "lookup")]),
        with_conversation(say("settled"), "resp_3"),
        with_conversation(say("done"), "resp_4"),
    ]));
    let mut history = History::new(Broken::default());
    history.load = false;
    let agent = TestAgent::new(&client, &[gives("lookup", "found")])
        .provider(history)
        .chat(Fault::at([2, 3, 5]))
        .each_call();
    let session = Session::new();
    // The model fails, and the request with the result fails too.
    assert!(agent.run(&session, ["go"], false).await.end.is_err());
    assert_eq!(recorded_results(&session).len(), 1);
    // The service takes the old result. Then the model fails again, and the service takes the new result.
    assert!(agent.run(&session, ["next"], false).await.end.is_err());
    assert_eq!(recorded(&session), []);
    agent.run(&session, ["next"], false).await.end.unwrap();
    assert_eq!(sent(&client.requests()[3]), ["user:text:next"]);
}

/// The caller goes on with work in the background. When the answer is there, a request with the token would get it again.
#[tokio::test]
async fn a_token_of_finished_work_is_not_sent_again() {
    let token = ContinuationToken(serde_json::from_value(json!({"response_id": "r"})).unwrap());
    for is_down in [false, true] {
        let client = storing(FakeClient::new([
            calls_on(Some("resp_1"), vec![call("1", "lookup")]),
            with_conversation(say("done"), "resp_2"),
        ]));
        let mut agent = TestAgent::new(&client, &[gives("lookup", "found")]);
        agent.options.continuation_token = Some(token.clone());
        if is_down {
            agent = agent.chat(Fault::at([2]));
        }
        let end = agent.run(&Session::new(), ["go"], false).await.end;
        assert_eq!(end.is_err(), is_down);
        let requests = client.requests();
        assert_eq!(requests[0].options.continuation_token, Some(token.clone()));
        assert_eq!(requests[1].options.continuation_token, None);
        assert_eq!(sent(&requests[1]), ["tool:function_result:1"]);
    }
}

/// The model answers, a late message makes the run go on, and then the model fails. The person saw the first answer, so the next run
/// must have it, in its place and one time.
#[tokio::test]
async fn an_answer_before_a_late_message_is_not_lost() {
    for saves_each_call in [false, true] {
        let client = FakeClient::new([
            say("first answer"),
            calls_on(None, vec![call("1", "lookup")]),
            say("done"),
        ]);
        let inbox = Inbox::new();
        inbox.put_at_close("m1", Message::user("also this"));
        let mut agent = TestAgent::with_history(&client, &[gives("lookup", "found")]);
        agent.saves_each_call = saves_each_call;
        agent.late_messages = Some(Arc::new(inbox));
        let session = Session::new();
        let failing = agent.clone().chat(Fault::at([3]));
        assert!(failing.run(&session, ["go"], false).await.end.is_err());
        let session = reloaded(&session);
        agent.late_messages = None;
        agent.run(&session, ["next"], false).await.end.unwrap();
        let expected = [
            "user:text:go",
            "assistant:text:first answer",
            "user:text:also this",
            "assistant:function_call:1",
            "tool:function_result:1",
            "user:text:next",
        ];
        assert_eq!(sent(&client.requests()[2]), expected, "{saves_each_call}");
        assert_eq!(recorded(&session), []);
    }
}
