//! A program sends a request, goes away, and reads the parts of the answer from another place.

mod test_sample_reliable_streaming {
    use std::sync::Arc;

    use agent_framework_core::types::Content;
    use agent_framework_durable::DurableRunRequest;
    use agent_framework_durable::client::{LiveUpdate, RunHandle};
    use agent_framework_durable::live::{LiveKind, MemoryLive};
    use agent_framework_testkit::{FakeClient, Reply, in_time, update};
    use futures_util::StreamExt;

    use crate::town::{Town, agent};

    async fn start() -> (Town, RunHandle) {
        let parts = ["A day ", "in ", "Seattle."].map(|text| update(vec![Content::text(text)]));
        let model = FakeClient::new([Reply::Updates(parts.into())]);
        let live = Arc::new(MemoryLive::new());
        let mut town = Town::open(|tasks| {
            let planner = agent("TravelPlanner", &model, vec![]);
            planner
                .with_live(Arc::clone(&live) as _)
                .register(tasks)
                .unwrap();
        });
        town.client = town.client.with_live(live);
        let planner = town.agent("TravelPlanner");
        let mut request = DurableRunRequest::new("Plan a day in Seattle.", "trip").unwrap();
        request.wait_for_response = false;
        let session = planner.create_session();
        let accepted = planner.ask(&request, Some(&session)).await.unwrap();
        assert_eq!(
            accepted.response.additional_properties["durable_status"],
            "accepted"
        );
        // Only the address and the id of the request are necessary to find it again.
        let address = session.address().unwrap().unwrap();
        let handle = town.agent("TravelPlanner").handle(address, "trip").unwrap();
        (town, handle)
    }

    fn text(updates: &[LiveUpdate]) -> String {
        let texts = updates.iter().map(|one| match &one.kind {
            LiveKind::Update(update) => update.text(),
            _ => String::new(),
        });
        texts.collect()
    }

    #[tokio::test]
    async fn test_agent_run_and_stream() {
        let (_town, handle) = start().await;
        let updates = handle.updates(None).map(Result::unwrap);
        let updates: Vec<_> = in_time(updates.collect()).await;
        assert_eq!(text(&updates), "A day in Seattle.");
        assert!(matches!(updates.last().unwrap().kind, LiveKind::Ended));
    }

    #[tokio::test]
    async fn test_stream_with_cursor_resumption() {
        let (_town, handle) = start().await;
        let updates = handle.updates(None).map(Result::unwrap);
        let first: Vec<_> = in_time(updates.take(2).collect()).await;
        let cursor = first.last().unwrap().cursor.clone();
        let rest = handle.updates(Some(cursor)).map(Result::unwrap);
        let rest: Vec<_> = in_time(rest.collect()).await;
        assert_eq!(text(&first), "A day ");
        assert_eq!(text(&rest), "in Seattle.");
    }
}
