use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, in_time, update};

use super::*;

#[tokio::test]
async fn each_part_is_shown_when_it_arrives() {
    let parts = ["A light ", "in the ", "fog."];
    let updates: Vec<_> = parts.map(|part| update(vec![Content::text(part)])).into();
    let model = FakeClient::new([updates]);
    let mut shown = Vec::new();
    let story = tell(Arc::new(model), |part| shown.push(part.to_owned()));
    assert_eq!(in_time(story).await.unwrap(), "A light in the fog.");
    shown.retain(|part| !part.is_empty());
    assert_eq!(shown, parts);
}
