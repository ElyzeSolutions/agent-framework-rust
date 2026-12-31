//! The host answers its call, the calls that waited for it run, and then the model fails. The result of the host belongs to the
//! caller, so a request without it would leave its call open at the service.

use agent_framework_core::{Session, keys};
use agent_framework_testkit::{
    FakeClient, Fault, StrictPairs, TestAgent, answer, recorded_results, say,
};

use super::{
    assert_failed, call, decide, gives, host_answer, host_tool, on, on_service, real, result_ids,
    storing,
};

fn client(name: &str) -> FakeClient {
    let batch = vec![call("h1", "host_tool"), call("x1", name)];
    storing(FakeClient::new([
        on("resp_1", answer(batch)),
        on("resp_2", say("final")),
    ]))
}

#[tokio::test]
async fn test_failed_mixed_host_resume_keeps_local_result_for_retry() {
    for is_streamed in [false, true] {
        let client = client("local_tool");
        let local = gives("local_tool", "local-result");
        let (agent, requests, session) = on_service(&client, &[local.clone(), host_tool()]);
        let agent = agent.chat(Fault::at([2]));
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let result = host_answer(&paused);
        let failed = agent.run(&session, [result.clone()], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(local.call_count(), 1);
        assert_eq!(recorded_results(&session), [real("x1", "local-result")]);
        assert_eq!(session.service_id(), Some("resp_1".into()));

        let retry = agent.run(&session, [result], is_streamed).await;
        assert_eq!(retry.response().text(), "final");
        assert_eq!(local.call_count(), 1);
        assert_eq!(result_ids(&requests.last()), ["h1", "x1"]);
        assert!(!session.contains(keys::SETTLEMENT));
        assert_eq!(session.service_id(), Some("resp_2".into()));
    }
}

#[tokio::test]
async fn test_failed_mixed_host_approval_keeps_local_result_for_retry() {
    for is_streamed in [false, true] {
        let client = client("guarded");
        let guarded = gives("guarded", "guarded-result").needs_approval();
        let (agent, requests, session) = on_service(&client, &[guarded.clone(), host_tool()]);
        let agent = agent.chat(Fault::at([2]));
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let resume = [host_answer(&paused), decide(&paused, true)];
        let failed = agent.run(&session, resume.clone(), is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(guarded.call_count(), 1);
        assert_eq!(recorded_results(&session), [real("x1", "guarded-result")]);

        let done = agent.run(&session, resume, is_streamed).await;
        assert_eq!(done.response().text(), "final");
        assert_eq!(guarded.call_count(), 1);
        assert_eq!(result_ids(&requests.last()), ["h1", "x1"]);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

#[tokio::test]
async fn test_failed_mixed_host_resume_with_local_history_records_the_local_result_once() {
    for is_streamed in [false, true] {
        let batch = vec![call("h1", "host_tool"), call("l1", "local_tool")];
        let client = FakeClient::new([answer(batch), say("final")]);
        let local = gives("local_tool", "local-result");
        let agent = TestAgent::with_history(&client, &[local.clone(), host_tool()])
            .chat(Fault::at([2]))
            .chat(StrictPairs);
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let result = host_answer(&paused);
        let failed = agent.run(&session, [result.clone()], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(local.call_count(), 1);
        assert_eq!(recorded_results(&session), [real("l1", "local-result")]);

        let retry = agent.run(&session, [result], is_streamed).await;
        assert_eq!(retry.response().text(), "final");
        assert_eq!(local.call_count(), 1);
    }
}

/// An earlier run got the result of the host. No request has carried it, so it waits together with the new one.
#[tokio::test]
async fn test_failed_approval_after_a_partial_host_resume_keeps_the_staged_host_result() {
    for is_streamed in [false, true] {
        let client = client("guarded");
        let guarded = gives("guarded", "guarded-result").needs_approval();
        let (agent, requests, session) = on_service(&client, &[guarded.clone(), host_tool()]);
        let agent = agent.chat(Fault::at([2]));
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let part = agent
            .run(&session, [host_answer(&paused)], is_streamed)
            .await;
        part.end.unwrap();
        let approval = decide(&paused, true);
        let failed = agent.run(&session, [approval.clone()], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(guarded.call_count(), 1);
        assert_eq!(recorded_results(&session), [real("x1", "guarded-result")]);

        let done = agent.run(&session, [approval], is_streamed).await;
        assert_eq!(done.response().text(), "final");
        assert_eq!(guarded.call_count(), 1);
        let mut sent = result_ids(&requests.last());
        sent.sort();
        assert_eq!(sent, ["h1", "x1"]);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

#[tokio::test]
async fn test_failed_model_call_after_a_host_mixed_resume_sends_no_settlement_request() {
    for is_streamed in [false, true] {
        let client = client("guarded");
        let tools = [gives("guarded", "ok").needs_approval(), host_tool()];
        let (agent, requests, session) = on_service(&client, &tools);
        let agent = agent.chat(Fault::at([2]));
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let resume = [host_answer(&paused), decide(&paused, true)];
        let failed = agent.run(&session, resume, is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(requests.all().len(), 2);
    }
}
