//! The spans of runs on the screen.

use agent_framework_devui::trace::TraceLayer;
use agent_framework_devui::{DevUi, Entity};
use agent_framework_testkit::{Act, ActingAgent};
use serde_json::{Value, json};
use tracing_subscriber::layer::SubscriberExt as _;

use crate::site::{Site, of_type};

/// It does its work in a span with the words of the person.
fn traced() -> ActingAgent {
    ActingAgent::new(Act::decide(|request| {
        let words = request.input[0].text();
        let outer = tracing::info_span!("outer", words, count = 3);
        let _outer = outer.enter();
        tracing::debug_span!("detail").in_scope(|| {
            tracing::info_span!("inner").in_scope(|| {});
        });
        Act::say("ok")
    }))
}

fn spans(events: &[Value]) -> Vec<&Value> {
    let spans = of_type(events, "response.trace.completed").into_iter();
    let spans = spans.map(|event| &event["data"]);
    spans.filter(|span| span["type"] == "trace_span").collect()
}

#[tokio::test]
async fn each_run_gets_its_own_spans() {
    let subscriber = tracing_subscriber::registry().with(TraceLayer);
    let _reader = tracing::subscriber::set_default(subscriber);
    let site = Site::new(DevUi::new().entity(Entity::agent(traced()).id("agent")));
    let (first, second) = (site.conversation().await, site.conversation().await);
    let (one, two) = tokio::join!(
        site.run_in("agent", json!("one"), Some(&first)),
        site.run_in("agent", json!("two"), Some(&second)),
    );
    for (events, words, id) in [(&one, "one", &first), (&two, "two", &second)] {
        // The screen does not show an event with a lower number than the one before.
        let numbers: Vec<_> = events
            .iter()
            .map(|event| event["sequence_number"].as_u64())
            .collect();
        assert!(numbers.is_sorted_by(|one, next| one < next), "{numbers:?}");
        let spans = spans(events);
        assert_eq!(spans.len(), 2, "{spans:?}");
        // The inner span ends first. The span between the two is too small for the screen.
        let (inner, outer) = (spans[0], spans[1]);
        assert_eq!(inner["operation_name"], "inner");
        assert_eq!(inner["parent_span_id"], outer["span_id"]);
        assert_eq!(inner["trace_id"], outer["trace_id"]);
        assert_eq!(outer["parent_span_id"], Value::Null);
        assert_eq!(outer["attributes"], json!({ "words": words, "count": 3 }));
        assert_eq!(outer["response_id"], events[0]["response"]["id"]);
        // The screen finds them again with the conversation.
        let path = format!("/v1/conversations/{id}/items");
        let items = site.get(&path).await.json();
        let kept = items["metadata"]["traces"].as_array().unwrap();
        assert_eq!(kept.iter().collect::<Vec<_>>(), spans);
    }
}
