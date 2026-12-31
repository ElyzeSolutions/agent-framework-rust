//! The service keeps the conversation, and something else than the model fails.

use agent_framework_core::types::{Content, ErrorKind, Message};
use agent_framework_core::{History, Session, StopToken};
use agent_framework_testkit::{
    FakeClient, Fault, Reply, TestAgent, describe, in_time, recorded_results, results, say, update,
};
use serde_json::json;

use super::{Broken, call, calls_on, gives, held, storing, with_conversation};

/// A stop sends nothing more, so the next run gives the results to the service. It starts no tool of the old batch.
#[tokio::test]
async fn a_stop_during_a_tool_leaves_the_results_for_the_next_run() {
    let quick = gives("quick", "ok");
    let (slow, _end) = held("slow", "never");
    let calls = vec![call("1", "quick"), call("2", "slow")];
    let client = storing(FakeClient::new([
        calls_on(Some("resp_1"), calls),
        with_conversation(say("done"), "resp_2"),
    ]));
    let mut agent = TestAgent::new(&client, &[quick.clone(), slow.clone()]);
    let stop = StopToken::new();
    agent.stop = stop.clone();
    let session = Session::new();
    let (failed, ()) = tokio::join!(
        agent.run(&session, ["go"], false),
        in_time(async {
            while quick.call_count() + slow.call_count() < 2 {
                tokio::task::yield_now().await;
            }
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            stop.stop("enough");
        })
    );
    assert_eq!(failed.end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(client.calls(), 1);

    agent.stop = StopToken::new();
    agent.run(&session, ["next"], true).await.end.unwrap();
    assert_eq!(quick.call_count() + slow.call_count(), 2);
    let last = &client.requests()[1];
    assert_eq!(last.options.conversation_id.as_deref(), Some("resp_1"));
    let sent = results(last.messages.visible());
    assert_eq!(sent[0], ("1", "ok"));
    assert!(sent[1].1.contains("not known whether"));
    assert_eq!(session.service_id(), Some(json!("resp_2")));
    assert_eq!(recorded_results(&session), []);
}

/// The service took the results, and then the history cannot save. Python gives the same results to the service a second time.
#[tokio::test]
async fn a_failed_save_is_no_failure_of_the_model() {
    for is_streamed in [false, true] {
        let disk = Broken::new(&[], &[2]);
        let lookup = gives("lookup", "found");
        let client = storing(FakeClient::new([
            calls_on(Some("resp_1"), vec![call("1", "lookup")]),
            with_conversation(say("answer"), "resp_2"),
            with_conversation(say("done"), "resp_3"),
        ]));
        let agent = TestAgent::new(&client, std::slice::from_ref(&lookup))
            .provider(History::new(disk.clone()))
            .each_call();
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_eq!(failed.end.unwrap_err().to_string(), "disk is full");
        assert_eq!(client.calls(), 2, "the service has the results");
        assert_eq!(session.service_id(), Some(json!("resp_2")));
        assert_eq!(recorded_results(&session), []);

        agent
            .run(&session, ["next"], is_streamed)
            .await
            .end
            .unwrap();
        let last = &client.requests()[2];
        assert_eq!(describe(last.messages.visible()), ["user:text:next"]);
        assert_eq!(last.options.conversation_id.as_deref(), Some("resp_2"));
        assert_eq!(lookup.call_count(), 1);
    }
}

/// The save of the answer with the calls fails, so its tools do not run. The service waits for results all the same.
#[tokio::test]
async fn calls_of_an_answer_that_nobody_saved_get_a_result() {
    let disk = Broken::new(&[], &[1]);
    let lookup = gives("lookup", "found");
    let client = storing(FakeClient::new([
        calls_on(Some("resp_1"), vec![call("1", "lookup")]),
        with_conversation(say("done"), "resp_2"),
    ]));
    let agent = TestAgent::new(&client, std::slice::from_ref(&lookup))
        .provider(History::new(disk))
        .each_call();
    let session = Session::new();
    assert!(agent.run(&session, ["go"], false).await.end.is_err());
    assert_eq!(session.service_id(), Some(json!("resp_1")));

    agent.run(&session, ["next"], false).await.end.unwrap();
    assert_eq!(lookup.call_count(), 0);
    let last = &client.requests()[1];
    let sent = results(last.messages.visible());
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1.contains("did not run"));
    let expected = ["tool:function_result:1", "user:text:next"];
    assert_eq!(describe(last.messages.visible()), expected);
}

/// A stream breaks after its first part. The conversation stays at the last complete answer. Python moves it to the broken one.
#[tokio::test]
async fn a_broken_answer_does_not_move_the_conversation() {
    let mut part = update(vec![Content::text("part")]);
    part.conversation_id = Some("resp_2".to_owned());
    let client = storing(FakeClient::new([
        Reply::from(calls_on(Some("resp_1"), vec![call("1", "lookup")])),
        Reply::from(vec![part.clone(), part]),
    ]));
    let agent = TestAgent::new(&client, &[gives("lookup", "found")])
        .chat(Fault::at([3]))
        .chat(Fault::after_updates(2, 1));
    let session = Session::new();
    let failed = agent.run(&session, vec![Message::user("go")], true).await;
    assert_eq!(failed.end.unwrap_err().to_string(), "stream died");
    assert_eq!(session.service_id(), Some(json!("resp_1")));
    assert_eq!(recorded_results(&session).len(), 1);
}

#[tokio::test]
#[ignore = "finding 4"]
async fn review_settlement_omits_provider_results() {
    use agent_framework_core::{MiddlewareSet, ToolCall, ToolError, from_fn};
    use agent_framework_testkit::{Play, options};

    let client = storing(FakeClient::new([
        calls_on(
            Some("first"),
            vec![
                call("remote", "lookup"),
                Content::function_result("remote", "known"),
                call("local", "finish"),
            ],
        ),
        with_conversation(say("done"), "second"),
    ]));
    let end = from_fn(|call: &mut ToolCall, _| {
        call.output = Some(vec![Content::text("ok")]);
        Box::pin(async { Err(ToolError::EndRun(None)) })
    });
    Play::new(&client, options(&[gives("finish", "ok")]))
        .middleware(MiddlewareSet::new().with_tool(end))
        .whole()
        .await
        .unwrap();
    assert_eq!(
        results(client.requests()[1].messages.visible()),
        [("local", "ok")]
    );
}
