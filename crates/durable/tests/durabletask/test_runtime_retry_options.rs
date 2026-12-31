//! Only a new refusal of the service allows another try.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::{FakeClient, Reply};
use serde_json::json;

use crate::service::{
    builder, check_failed, durable, host, kept, missing_parent, refuse, request, storing, taken,
};

fn broken(error: Error) -> Reply {
    Reply::Broken(Vec::new(), error)
}

#[tokio::test(start_paused = true)]
async fn test_stale_retry_refusal_cannot_authorize_another_actual_dispatch() {
    for refusals in [1, 2] {
        for is_wrapped in [false, true] {
            let refused: Vec<_> = (0..refusals)
                .map(|number| missing_parent(&format!("fresh refusal {number}")))
                .collect();
            let old = refused.last().unwrap().clone();
            let (last, kind, text) = if is_wrapped {
                let text = "unrelated failure after fresh refusals";
                (
                    Error::new(ErrorKind::Agent, text).with_source(old),
                    "Agent",
                    text.to_owned(),
                )
            } else {
                let text = old.message().to_owned();
                (old, "ChatClient", text)
            };
            let replies = refused.into_iter().chain([last]).map(broken);
            let extra = Reply::from(kept("unexpected extra dispatch", "S1"));
            let client = storing(FakeClient::new(replies.chain([extra])));
            let mut host = host(durable(builder(&client)));
            let answer = host.run(request("first", &["B"])).await;
            check_failed(&host, "first", &answer, kind, &text);
            assert_eq!(client.calls(), refusals + 1);
            assert_eq!(taken(&host).len(), 0);
            let again = host.run(request("first", &["B"])).await;
            assert_eq!(json!(again), json!(answer));
            assert_eq!(client.calls(), refusals + 1);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_fresh_identical_structured_refusals_retry_despite_old_exception_links() {
    let refusals = (0..3).map(|_| refuse("same service refusal"));
    let last = Reply::from(kept("fourth dispatch accepted", "S1"));
    let client = storing(FakeClient::new(refusals.chain([last])));
    let mut host = host(durable(builder(&client)));
    let answer = host.run(request("first", &["B"])).await;
    assert_eq!(answer.text(), "fourth dispatch accepted");
    assert_eq!((client.calls(), host.writes), (4, 1));
    assert_eq!(taken(&host), ["occ-B"]);
}
