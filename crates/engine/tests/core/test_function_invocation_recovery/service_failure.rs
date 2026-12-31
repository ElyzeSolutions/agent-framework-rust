//! The service keeps the conversation, and a model call fails after a tool ran. The results go to the service in a request of their
//! own, because it refuses each later request while a call is open.

use agent_framework_core::keys;
use agent_framework_core::types::{ChatResponseUpdate, Content, FinishReason};
use agent_framework_testkit::{FakeClient, Fault, Logs, Reply, say, update};
use serde_json::json;

use super::{
    NOTHING, assert_failed, assert_settles, call, calls, halts, lookup, on, on_service, result_ids,
    storing,
};
use agent_framework_testkit::recorded_results;

/// Updates of one answer in this conversation.
fn updates(conversation: &str, parts: &[Content]) -> Reply {
    let updates = parts.iter().map(|part| ChatResponseUpdate {
        conversation_id: Some(conversation.to_owned()),
        finish_reason: Some(FinishReason::STOP),
        ..update(vec![part.clone()])
    });
    updates.collect::<Vec<_>>().into()
}

#[tokio::test]
async fn test_failed_model_call_after_a_tool_settles_the_service_conversation() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "lookup")),
            on("resp_2", say("settled")),
        ]));
        let lookup = lookup();
        let (agent, requests, session) = on_service(&client, std::slice::from_ref(&lookup));
        let agent = agent.chat(Fault::at([2]));
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(lookup.call_count(), 1);
        let requests = requests.all();
        assert_eq!(requests.len(), 3);
        assert_eq!(result_ids(&requests[1]), ["c1"]);
        assert_settles(&requests[2], "resp_1", &["c1"]);
        assert_eq!(session.service_id(), Some("resp_2".into()));
        assert!(!session.contains(keys::SETTLEMENT));
        assert!(!session.contains(keys::OPEN_BATCH));
    }
}

#[tokio::test]
async fn test_failed_model_call_settles_only_the_results_the_service_has_not_seen() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "lookup")),
            on("resp_2", calls("c2", "lookup")),
            on("resp_3", say("settled")),
        ]));
        let (agent, requests, session) = on_service(&client, &[lookup()]);
        let agent = agent.chat(Fault::at([3]));
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_settles(&requests.last(), "resp_2", &["c2"]);
        assert_eq!(session.service_id(), Some("resp_3".into()));
    }
}

#[tokio::test]
async fn test_failed_final_model_call_settles_the_service_conversation() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "lookup")),
            on("resp_2", say("settled")),
        ]));
        let (agent, requests, session) = on_service(&client, &[lookup()]);
        let agent = agent
            .config(|config| config.limits.model_calls = 1)
            .chat(Fault::at([2]));
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_settles(&requests.last(), "resp_1", &["c1"]);
        assert_eq!(session.service_id(), Some("resp_2".into()));
    }
}

#[tokio::test]
async fn test_stream_that_fails_midway_settles_the_service_conversation() {
    let parts = [Content::text("par"), Content::text("tial")];
    let client = storing(FakeClient::new([
        updates("resp_1", &[call("c1", "lookup")]),
        updates("resp_2", &parts),
        on("resp_3", say("settled")).into(),
    ]));
    let (agent, requests, session) = on_service(&client, &[lookup()]);
    let agent = agent.chat(Fault::after_updates(2, 1));
    let failed = agent.run(&session, ["go"], true).await;
    assert_failed(&failed, "stream died");
    assert_settles(&requests.last(), "resp_1", &["c1"]);
    assert_eq!(session.service_id(), Some("resp_3".into()));
}

#[tokio::test]
async fn test_stream_failure_at_each_stage_settles_the_service_conversation() {
    let stages = [
        (None, Fault::at_end(2), "final response died"),
        (Some(1), Fault::after_updates(2, 1), "stream died"),
        (Some(1), Fault::at_end(2), "final response died"),
    ];
    for (limit, fault, text) in stages {
        let last = updates("resp_2", &[Content::text("partial")]);
        let client = storing(FakeClient::new([updates(
            "resp_1",
            &[call("c1", "lookup")],
        )]));
        let client = match limit {
            // The last request without tools gets its answer from another list.
            Some(_) => client.with_final(last),
            None => client.then(last),
        };
        let client = client.then(on("resp_3", say("settled")));
        let (agent, requests, session) = on_service(&client, &[lookup()]);
        let agent = agent.chat(fault).config(|config| {
            if let Some(limit) = limit {
                config.limits.model_calls = limit;
            }
        });
        let failed = agent.run(&session, ["go"], true).await;
        assert_failed(&failed, text);
        assert_settles(&requests.last(), "resp_1", &["c1"]);
        assert_eq!(session.service_id(), Some("resp_3".into()));
    }
}

#[tokio::test]
async fn test_settlement_after_a_model_failure_is_not_a_background_request() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "lookup")),
            on("resp_2", say("settled")),
        ]));
        let (agent, requests, session) = on_service(&client, &[lookup()]);
        let mut agent = agent.chat(Fault::at([2]));
        let extra = &mut agent.options.extra;
        extra.insert("background".to_owned(), json!(true));
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        let requests = requests.all();
        let background = |place: usize| requests[place].options.extra["background"].clone();
        assert_eq!((background(1), background(2)), (json!(true), json!(false)));
    }
}

#[tokio::test]
async fn test_failed_settlement_keeps_the_model_error_and_the_continuation() {
    for (is_streamed, logs_private_data) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let logs = Logs::start();
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "lookup")),
            on("resp_2", say("done")),
        ]));
        let lookup = lookup();
        let (agent, requests, session) = on_service(&client, std::slice::from_ref(&lookup));
        let agent = agent
            .config(|config| config.logs_private_data = logs_private_data)
            .chat(Fault::at([2, 3]));
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(requests.all().len(), 3);
        let warnings = logs.warnings().into_iter();
        let warnings: Vec<_> = warnings
            .filter(|line| line.contains("Failed to settle dangling function calls"))
            .collect();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].contains("model down"), logs_private_data);
        assert_eq!(session.service_id(), Some("resp_1".into()));
        let expected = [("c1".to_owned(), "found".to_owned(), None)];
        assert_eq!(recorded_results(&session), expected);

        let retry = agent.run(&session, NOTHING, is_streamed).await;
        assert_eq!(retry.response().text(), "done");
        assert_eq!(lookup.call_count(), 1);
        assert_eq!(result_ids(&requests.last()), ["c1"]);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

#[tokio::test]
async fn test_failed_first_model_call_sends_no_settlement_request() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::default());
        let (agent, requests, session) = on_service(&client, &[lookup()]);
        let agent = agent.chat(Fault::at([1]));
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(requests.all().len(), 1);
        assert_eq!(session.service_id(), None);
    }
}

#[tokio::test]
async fn test_terminal_settlement_extends_the_response_that_ended_the_run() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "lookup")),
            on("resp_2", calls("c2", "halt")),
            on("resp_3", say("settled")),
        ]));
        let (agent, requests, session) = on_service(&client, &[lookup(), halts("halt", "stopped")]);
        let played = agent.run(&session, ["go"], is_streamed).await;
        assert!(played.end.is_ok());
        assert_settles(&requests.last(), "resp_2", &["c2"]);
        assert_eq!(session.service_id(), Some("resp_3".into()));
    }
}

#[tokio::test]
async fn test_failed_terminal_settlement_keeps_the_result_for_retry() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "halt")),
            on("resp_2", say("done")),
        ]));
        let halt = halts("halt", "stopped");
        let (agent, requests, session) = on_service(&client, std::slice::from_ref(&halt));
        let agent = agent.chat(Fault::at([2]));
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(halt.call_count(), 1);
        assert_eq!(session.service_id(), Some("resp_1".into()));
        let expected = [("c1".to_owned(), "stopped".to_owned(), None)];
        assert_eq!(recorded_results(&session), expected);

        let retry = agent.run(&session, NOTHING, is_streamed).await;
        assert_eq!(retry.response().text(), "done");
        assert_eq!(halt.call_count(), 1);
        let last = requests.last();
        assert_eq!(last.options.conversation_id.as_deref(), Some("resp_1"));
        assert_eq!(result_ids(&last), ["c1"]);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

/// An error of the service in the middle of a stream is a failure of the model, so the results go to the service.
#[tokio::test]
async fn test_provider_stream_failure_hook_runs_for_a_provider_error() {
    let error = agent_framework_core::types::Error::other("provider failed");
    let client = storing(FakeClient::new([
        Reply::from(on("resp_1", calls("c1", "lookup"))),
        Reply::Broken(vec![update(vec![Content::text("1")])], error),
        on("resp_2", say("settled")).into(),
    ]));
    let (agent, requests, session) = on_service(&client, &[lookup()]);
    let failed = agent.run(&session, ["go"], true).await;
    assert_failed(&failed, "provider failed");
    assert_settles(&requests.last(), "resp_1", &["c1"]);
}
