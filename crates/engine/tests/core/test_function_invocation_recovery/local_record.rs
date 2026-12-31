//! The program keeps the history. The session keeps the results until a history has them.

use agent_framework_core::{Session, keys};
use agent_framework_testkit::{
    FakeClient, Fault, Requests, StrictPairs, TestAgent, describe, recorded_results, reloaded,
    saved_history, say,
};

use super::{ABORT_RESULT, IN_JSON, NOTHING, assert_failed, call, calls, lookup, refuses};

#[tokio::test]
async fn test_recorded_result_survives_session_serialization() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "lookup"), say("done")]);
        let lookup = lookup();
        let agent = TestAgent::with_history(&client, std::slice::from_ref(&lookup))
            .chat(Fault::at([2]))
            .chat(StrictPairs);
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");

        let session = reloaded(&session);
        let played = agent.run(&session, NOTHING, is_streamed).await;
        assert_eq!(played.response().text(), "done");
        assert_eq!(lookup.call_count(), 1);
        let expected = [
            "user:text:go",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "assistant:text:done",
        ];
        assert_eq!(describe(&saved_history(&session)), expected);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

#[tokio::test]
async fn test_failed_model_call_on_local_history_sends_no_settlement_request() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "lookup")]);
        let requests = Requests::new();
        let agent = TestAgent::with_history(&client, &[lookup()])
            .chat(requests.clone())
            .chat(Fault::at([2]));
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(requests.all().len(), 2);
        let expected = [("c1".to_owned(), "found".to_owned(), None)];
        assert_eq!(recorded_results(&session), expected);
    }
}

#[tokio::test]
async fn test_tool_body_failure_records_the_abort_result() {
    use agent_framework_core::{ToolCall, from_fn};
    for (is_streamed, has_middleware) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let client = FakeClient::new([calls("c1", "refusing_tool")]);
        let tools = [refuses("refusing_tool", "tool refused")];
        let mut agent = TestAgent::with_history(&client, &tools);
        if has_middleware {
            agent = agent.tool(from_fn(|call: &mut ToolCall, next| {
                Box::pin(async move { next.run(call).await })
            }));
        }
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "tool refused");
        let expected = (
            "c1".to_owned(),
            ABORT_RESULT.to_owned(),
            Some(IN_JSON.to_owned()),
        );
        assert_eq!(recorded_results(&session), [expected]);
    }
}

#[tokio::test]
async fn test_unknown_function_abort_records_its_result_and_keeps_the_session_usable() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([
            agent_framework_testkit::answer(vec![call("c1", "missing")]),
            say("hello"),
        ]);
        let agent = TestAgent::with_history(&client, &[lookup()])
            .config(|config| config.stops_on_unknown_tool = true)
            .chat(StrictPairs);
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "Requested function \"missing\" not found");

        let results = recorded_results(&session);
        let [(call_id, text, error)] = results.as_slice() else {
            panic!("one result: {results:?}")
        };
        assert_eq!((call_id.as_str(), error.as_deref()), ("c1", Some(IN_JSON)));
        let start = "Error: Tool execution was aborted before a result was produced.";
        assert!(text.starts_with(start), "{text}");
        assert!(text.contains("Requested function \"missing\" not found"));

        let session = reloaded(&session);
        let next = agent.run(&session, ["hi"], is_streamed).await;
        assert_eq!(next.response().text(), "hello");
    }
}
