//! A run goes on after the answer of a person or of the host, and one of its calls stops the batch.

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{Session, Tool};
use agent_framework_testkit::{
    FakeClient, Requests, StrictPairs, TestAgent, answer, broken_pair, contents, describe,
    recorded, recorded_results, reloaded, saved_history, say,
};

use super::{
    ABORT_RESULT, NOTHING, REJECTED, aborted, assert_failed, assert_settles, call, calls, decide,
    gives, host_answer, host_tool, on, on_service, real, refuses, sent_results, storing,
};

/// The complete exchange of one approved call.
const EXCHANGE: [&str; 6] = [
    "user:text:go",
    "assistant:function_call:c1",
    "assistant:function_approval_request:c1",
    "user:function_approval_response:c1",
    "tool:function_result:c1",
    "assistant:text:final",
];

fn roles(messages: &[Message]) -> Vec<Role> {
    messages.iter().map(|one| one.role.clone()).collect()
}

#[tokio::test]
async fn test_aborted_approved_replay_records_results_only() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "guarded"), say("hello"), say("final")]);
        let guarded = refuses("guarded", "tool abort").needs_approval();
        let agent =
            TestAgent::with_history(&client, std::slice::from_ref(&guarded)).chat(StrictPairs);
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let approval = decide(&paused, true);
        let failed = agent.run(&session, [approval.clone()], is_streamed).await;
        assert_failed(&failed, "tool abort");
        // An earlier run has saved the call. A second copy would make the conversation unusable.
        assert_eq!(roles(&recorded(&session)), [Role::TOOL]);
        assert_eq!(recorded_results(&session), [aborted("c1")]);

        let next = agent.run(&reloaded(&session), ["hi"], is_streamed).await;
        assert_eq!(next.response().text(), "hello");
        let retry = agent.run(&session, [approval], is_streamed).await;
        assert_eq!(retry.response().text(), "final");
        assert_eq!(guarded.call_count(), 1);
        assert_eq!(describe(&saved_history(&session)), EXCHANGE);
    }
}

#[tokio::test]
async fn test_rejected_decision_survives_an_aborted_deferred_sibling() {
    for (is_streamed, is_rejected_first) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let lookup = refuses("lookup", "sibling abort");
        let guarded = gives("guarded", "guarded-result").needs_approval();
        let mut batch = vec![call("c-l", "lookup"), call("c-g", "guarded")];
        let mut expected = [aborted("c-l"), real("c-g", REJECTED)];
        if is_rejected_first {
            batch.reverse();
            expected.reverse();
        }
        let client = FakeClient::new([answer(batch), say("final")]);
        let requests = Requests::new();
        let agent = TestAgent::with_history(&client, &[lookup.clone(), guarded.clone()])
            .chat(StrictPairs)
            .chat(requests.clone());
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let rejection = decide(&paused, false);
        let failed = agent.run(&session, [rejection.clone()], is_streamed).await;
        assert_failed(&failed, "sibling abort");
        assert_eq!(recorded_results(&session), expected);

        let retry = agent.run(&session, [rejection], is_streamed).await;
        assert_eq!(retry.response().text(), "final");
        assert_eq!((lookup.call_count(), guarded.call_count()), (1, 0));
        let ids = expected.each_ref().map(|(call_id, ..)| call_id.as_str());
        let sent = requests.last();
        let shown = [
            "user:text:go".to_owned(),
            format!("assistant:function_call:{}", ids[0]),
            format!("assistant:function_call:{}", ids[1]),
            format!("tool:function_result:{}", ids[0]),
            format!("tool:function_result:{}", ids[1]),
        ];
        assert_eq!(describe(sent.messages.visible()), shown);
        let texts = expected.map(|(call_id, text, _)| (call_id, text));
        assert_eq!(sent_results(&sent), texts);
    }
}

#[tokio::test]
async fn test_aborted_replay_settles_a_rejected_decision_on_the_service_conversation() {
    for is_streamed in [false, true] {
        let batch = vec![call("c-l", "lookup"), call("c-g", "guarded")];
        let client = storing(FakeClient::new([
            on("resp_1", answer(batch)),
            on("resp_2", say("settled")),
        ]));
        let tools = [
            refuses("lookup", "sibling abort"),
            gives("guarded", "guarded-result").needs_approval(),
        ];
        let (agent, requests, session) = on_service(&client, &tools);
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let failed = agent
            .run(&session, [decide(&paused, false)], is_streamed)
            .await;
        assert_failed(&failed, "sibling abort");
        assert_settles(&requests.last(), "resp_1", &["c-l", "c-g"]);
        assert_eq!(session.service_id(), Some("resp_2".into()));
    }
}

#[tokio::test]
async fn test_decision_next_to_a_host_result_survives_an_aborted_deferred_sibling() {
    for (is_streamed, is_approved) in [(false, true), (false, false), (true, true), (true, false)] {
        let local = refuses("local_tool", "deferred abort");
        let guarded = gives("guarded", "guarded-result").needs_approval();
        let batch = vec![
            call("h1", "host_tool"),
            call("g1", "guarded"),
            call("l1", "local_tool"),
        ];
        let client = FakeClient::new([answer(batch), say("final")]);
        let requests = Requests::new();
        let tools = [local.clone(), guarded.clone(), host_tool()];
        // One call after the other: the approved one ends before the other one stops the batch.
        let agent = TestAgent::with_history(&client, &tools)
            .config(|config| config.is_parallel = false)
            .chat(StrictPairs)
            .chat(requests.clone());
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let resume = [host_answer(&paused), decide(&paused, is_approved)];
        let decided = if is_approved {
            "guarded-result"
        } else {
            REJECTED
        };
        let failed = agent.run(&session, resume.clone(), is_streamed).await;
        assert_failed(&failed, "deferred abort");
        let expected = [real("g1", decided), aborted("l1")];
        assert_eq!(recorded_results(&session), expected);

        let retry = agent.run(&session, resume, is_streamed).await;
        assert_eq!(retry.response().text(), "final");
        assert_eq!(local.call_count(), 1);
        assert_eq!(guarded.call_count(), u32::from(is_approved));
        let sent = requests.last();
        let shown = [
            "user:text:go",
            "assistant:function_call:h1",
            "assistant:function_call:g1",
            "assistant:function_call:l1",
            "tool:function_result:h1",
            "tool:function_result:g1",
            "tool:function_result:l1",
        ];
        assert_eq!(describe(sent.messages.visible()), shown);
        let texts = [("h1", "host result"), ("g1", decided), ("l1", ABORT_RESULT)];
        let texts = texts.map(|(call_id, text)| (call_id.to_owned(), text.to_owned()));
        assert_eq!(sent_results(&sent), texts);
    }
}

#[tokio::test]
async fn test_aborted_deferred_mixed_batch_records_results_only() {
    for is_streamed in [false, true] {
        let local = refuses("local_tool", "deferred abort");
        let batch = vec![call("h1", "host_tool"), call("l1", "local_tool")];
        let client = FakeClient::new([answer(batch), say("hello"), say("final")]);
        let agent =
            TestAgent::with_history(&client, &[local.clone(), host_tool()]).chat(StrictPairs);
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let result = host_answer(&paused);
        let failed = agent.run(&session, [result.clone()], is_streamed).await;
        assert_failed(&failed, "deferred abort");
        assert_eq!(local.call_count(), 1);
        assert_eq!(roles(&recorded(&session)), [Role::TOOL]);
        assert_eq!(recorded_results(&session), [aborted("l1")]);

        let next = agent.run(&reloaded(&session), ["hi"], is_streamed).await;
        assert_eq!(next.response().text(), "hello");
        let retry = agent.run(&session, [result], is_streamed).await;
        assert_eq!(retry.response().text(), "final");
        assert_eq!(local.call_count(), 1);
        let history = [
            "user:text:go",
            "assistant:function_call:h1",
            "assistant:function_call:l1",
            "tool:function_result:h1",
            "tool:function_result:l1",
            "assistant:text:final",
        ];
        assert_eq!(describe(&saved_history(&session)), history);
    }
}

/// The service has both calls of the batch. The result of the host never came to it, so it goes with the others.
#[tokio::test]
async fn test_aborted_deferred_mixed_batch_settles_service_conversation_with_host_result() {
    for is_streamed in [false, true] {
        let batch = vec![call("h1", "host_tool"), call("l1", "local_tool")];
        let client = storing(FakeClient::new([
            on("resp_1", answer(batch)),
            on("resp_2", say("settled")),
        ]));
        let tools = [refuses("local_tool", "deferred abort"), host_tool()];
        let (agent, requests, session) = on_service(&client, &tools);
        let paused = agent.run(&session, ["go"], is_streamed).await;
        assert_eq!(session.service_id(), Some("resp_1".into()));
        let failed = agent
            .run(&session, [host_answer(&paused)], is_streamed)
            .await;
        assert_failed(&failed, "deferred abort");
        assert_settles(&requests.last(), "resp_1", &["h1", "l1"]);
        assert_eq!(session.service_id(), Some("resp_2".into()));
    }
}

#[tokio::test]
async fn test_aborted_approved_replay_settles_service_conversation() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "guarded")),
            on("resp_2", say("settled")),
        ]));
        let tools = [refuses("guarded", "tool abort").needs_approval()];
        let (agent, requests, session) = on_service(&client, &tools);
        let paused = agent.run(&session, ["go"], is_streamed).await;
        assert_eq!(session.service_id(), Some("resp_1".into()));
        let failed = agent
            .run(&session, [decide(&paused, true)], is_streamed)
            .await;
        assert_failed(&failed, "tool abort");
        assert_settles(&requests.last(), "resp_1", &["c1"]);
        assert_eq!(session.service_id(), Some("resp_2".into()));
    }
}

/// A model request has carried the input of its run already. Only a batch of an earlier run goes with the input, and no call gets
/// two results.
#[tokio::test]
async fn test_abort_settles_one_output_per_call() {
    let text = |text: &str| Message::user(text);
    let own = |call_id: &str| Message::tool(vec![Content::function_result(call_id, "from input")]);
    let is_replay = [false, true, true];
    let inputs = ["h1", "h1", "c1"];
    let expected: [&[&str]; 3] = [&["c1"], &["h1", "c1"], &["c1"]];
    for ((is_replay, input), expected) in is_replay.into_iter().zip(inputs).zip(expected) {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "guarded")),
            on("resp_2", say("settled")),
        ]));
        let mut tool: Tool = refuses("guarded", "stop");
        if is_replay {
            tool = tool.needs_approval();
        }
        let (agent, requests, session) = on_service(&client, &[tool]);
        let failed = if is_replay {
            let paused = agent.run(&session, ["go"], false).await;
            let resume = [own(input), decide(&paused, true)];
            agent.run(&session, resume, false).await
        } else {
            agent.run(&session, [text("go"), own(input)], false).await
        };
        assert_failed(&failed, "stop");
        assert_settles(&requests.last(), "resp_1", expected);
        let sent = sent_results(&requests.last());
        let of_batch = sent.iter().find(|(call_id, _)| call_id == "c1").unwrap();
        assert_eq!(of_batch.1, ABORT_RESULT);
    }
}

/// The run that goes on has the decisions of a person. The results belong to the calls in them, and nothing else gets one.
#[tokio::test]
async fn test_pairing_unwraps_approval_responses_and_skips_content_that_is_not_a_call() {
    let batch = vec![call("c1", "guarded"), call("c2", "boom")];
    let client = FakeClient::new([answer(batch), say("final")]);
    let tools = [
        gives("guarded", "real").needs_approval(),
        refuses("boom", "stop").needs_approval(),
    ];
    let agent =
        TestAgent::with_history(&client, &tools).config(|config| config.is_parallel = false);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let mut resume = decide(&paused, true);
    resume.contents.insert(0, Content::text("noise"));
    let failed = agent.run(&session, [resume], false).await;
    assert_failed(&failed, "stop");
    assert_eq!(
        recorded_results(&session),
        [real("c1", "real"), aborted("c2")]
    );

    let requests = Requests::new();
    let agent = agent.chat(requests.clone());
    agent.run(&session, NOTHING, false).await.end.unwrap();
    let sent = requests.last();
    assert_eq!(broken_pair(sent.messages.visible()), None);
    let ids = contents(sent.messages.visible());
    assert_eq!(
        ids.iter()
            .filter(|one| one.as_function_result().is_some())
            .count(),
        2
    );
}
