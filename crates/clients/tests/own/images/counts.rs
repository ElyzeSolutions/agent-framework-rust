//! The counts of a stream with images.

use agent_framework_clients::ChatLayers as _;
use agent_framework_core::types::{Content, ContentKind, Message, UsageDetails};
use agent_framework_core::{ChatClient as _, ChatRequest};
use agent_framework_testkit::{FakeClient, in_time};

use super::{counted, draw, draws, options};

/// Each answer of the model counts from the start, and a reader takes the last count.
#[tokio::test]
async fn the_counts_of_a_stream_grow_over_all_answers() {
    let model = FakeClient::new([
        counted(vec![draw("c1", "a cat")], 10),
        counted(vec![Content::text("There it is.")], 20),
    ]);
    let client = model.layers().images(draws()).build();
    let request = ChatRequest::new(vec![Message::user("Draw a cat")], options());
    let mut stream = client.respond(request);
    let mut last = None;
    while let Some(update) = in_time(stream.next()).await {
        for content in update.unwrap().contents {
            if let ContentKind::Usage(usage) = &content.kind {
                last = usage.usage_details.get(UsageDetails::TOTAL);
            }
        }
    }
    assert_eq!(last, Some(30));
    let answer = in_time(stream.finish()).await.unwrap();
    assert_eq!(
        answer.usage_details.unwrap().get(UsageDetails::TOTAL),
        Some(30)
    );
}
