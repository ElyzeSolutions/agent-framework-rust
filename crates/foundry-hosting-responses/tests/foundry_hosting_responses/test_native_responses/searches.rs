//! A search at the provider whose call and result are in two rounds.

use serde_json::json;

use crate::support::Reply;
use crate::support::graphs::{QUERY, Search, counted, found};

const TOOLS: [&str; 2] = ["file_search", "web_search"];

/// The `added` and the `done` events of the search in a stream.
fn assert_events(reply: &Reply, kind: &str, status: &str) {
    if !reply.is_stream() {
        return;
    }
    let count = |event: &str| {
        let mut events = reply.events_of(event);
        events.retain(|event| event["item"]["type"] == kind);
        events
    };
    assert_eq!(count("response.output_item.added").len(), 1);
    let done = count("response.output_item.done");
    assert_eq!(done.len(), 1);
    assert_eq!(done[0]["item"]["status"], status);
}

fn kinds(reply: &Reply) -> Vec<String> {
    let answer = reply.answer();
    let items = answer["output"].as_array().unwrap().iter();
    items
        .map(|item| item["type"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn test_native_search_spans_workflow_flushes() {
    for tool in TOOLS {
        let kind = format!("{tool}_call");
        for case in 0..8 {
            let [is_structured, stream, store] = [1, 2, 4].map(|bit| case & bit != 0);
            let search = Search {
                is_structured,
                ..Search::new(tool)
            };
            let caller = counted(move || search.flow()).caller();
            let more = json!({"store": store, "stream": stream});
            let reply = caller.send("1", more).await;
            let item = reply.output().pop().unwrap();
            let mut expected = vec!["structured_outputs", &kind];
            if !is_structured {
                expected.remove(0);
            }
            assert_eq!(kinds(&reply), expected);
            assert_eq!(item["status"], "completed");
            if tool == "file_search" {
                assert_eq!(item["queries"], json!([QUERY]));
                assert_eq!(item["results"], json!([found()]));
            } else {
                assert_eq!(item["action"], json!({"type": "search", "query": QUERY}));
            }
            assert_events(&reply, &kind, "completed");
        }
    }
}

#[tokio::test]
async fn test_unmatched_native_search_is_finalized_at_workflow_terminal() {
    for tool in TOOLS {
        let search = Search {
            is_unmatched: true,
            ..Search::new(tool)
        };
        let reply = counted(move || search.flow()).caller().say("1").await;
        assert_eq!(reply.output().len(), 1);
        assert_eq!(kinds(&reply), [format!("{tool}_call")]);
        assert_eq!(reply.output()[0]["status"], "incomplete");
    }
}

#[tokio::test]
async fn test_workflow_failure_finalizes_committed_search_but_withholds_failed_superstep() {
    for tool in TOOLS {
        for (stream, store) in [(false, false), (false, true), (true, false), (true, true)] {
            let search = Search {
                fails: true,
                ..Search::new(tool)
            };
            let caller = counted(move || search.flow()).caller();
            let more = json!({"store": store, "stream": stream});
            let reply = caller.send("1", more).await;
            assert_eq!(reply.answer()["status"], "failed");
            let kind = format!("{tool}_call");
            assert_eq!(kinds(&reply), [kind.as_str()]);
            assert_eq!(reply.answer()["output"][0]["status"], "incomplete");
            assert!(!reply.body.contains("uncommitted output"));
            assert_events(&reply, &kind, "incomplete");
        }
    }
}
