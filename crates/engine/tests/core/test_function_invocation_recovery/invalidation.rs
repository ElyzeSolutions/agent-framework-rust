//! The provider takes its answer back, or somebody stops the run. No request may follow, and the next run has the results.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::{FakeClient, Fault, recorded_results, say};

use super::{NOTHING, assert_failed, calls, lookup, on, on_service, result_ids, storing};

fn invalidated() -> Error {
    let text = "provider invalidated the response";
    Error::new(ErrorKind::ResponseInvalidated, text)
}

#[tokio::test]
async fn test_invalidated_response_after_a_tool_ran_gets_no_settlement() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "lookup")),
            on("resp_2", say("done")),
        ]));
        let lookup = lookup();
        let fault = Fault::at([2]).with(invalidated());
        let (agent, requests, session) = on_service(&client, std::slice::from_ref(&lookup));
        let agent = agent.chat(fault.clone());
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_eq!(
            failed.end.unwrap_err().kind(),
            ErrorKind::ResponseInvalidated
        );
        assert_eq!(lookup.call_count(), 1);
        assert_eq!(fault.calls(), 2);
        assert_eq!(session.service_id(), Some("resp_1".into()));

        // Python forgets the result here, and the service then refuses each later request.
        assert_eq!(recorded_results(&session)[0].0, "c1");
        let next = agent.run(&session, NOTHING, is_streamed).await;
        assert_eq!(next.response().text(), "done");
        assert_eq!(result_ids(&requests.last()), ["c1"]);
        assert_eq!(lookup.call_count(), 1);
    }
}

#[tokio::test]
async fn test_invalidated_stream_after_a_tool_ran_gets_no_settlement() {
    let client = storing(FakeClient::new([
        on("resp_1", calls("c1", "lookup")),
        on("resp_2", say("partial")),
    ]));
    let lookup = lookup();
    let (agent, requests, session) = on_service(&client, std::slice::from_ref(&lookup));
    let agent = agent.chat(Fault::after_updates(2, 1).with(invalidated()));
    let failed = agent.run(&session, ["go"], true).await;
    assert_failed(&failed, "provider invalidated the response");
    assert_eq!(lookup.call_count(), 1);
    assert_eq!(requests.all().len(), 2);
    assert_eq!(session.service_id(), Some("resp_1".into()));
}

#[tokio::test]
async fn test_cancelled_model_call_gets_no_settlement() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "lookup")),
            on("resp_2", say("never")),
        ]));
        let (agent, requests, session) = on_service(&client, &[lookup()]);
        let cancelled = Error::new(ErrorKind::Cancelled, "cancelled");
        let agent = agent.chat(Fault::at([2]).with(cancelled));
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_eq!(failed.end.unwrap_err().kind(), ErrorKind::Cancelled);
        assert_eq!(requests.all().len(), 2);
        assert_eq!(session.service_id(), Some("resp_1".into()));
        assert_eq!(recorded_results(&session)[0].0, "c1");
    }
}
