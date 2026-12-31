//! A source is the same in each event.

use agent_framework_core::types::MergeMode;
use agent_framework_testkit::{Act, agent_update};
use serde_json::{Value, json};

use super::{read, with_mode};
use crate::support::Reply;
use crate::support::cites::{
    cited, container_note, container_updates, pages, search_updates, source_note, url, url_note,
};

/// All events and the last answer say these sources for the text.
fn assert_cited(reply: &Reply, text: &str, expected: &[Value]) {
    let notes = reply.events_of("response.output_text.annotation.added");
    let notes: Vec<_> = notes.iter().map(|event| &event["annotation"]).collect();
    assert_eq!(notes, expected.iter().collect::<Vec<_>>());
    let parts = reply.events_of("response.content_part.done").into_iter();
    let mut parts = parts.filter(|event| event["part"]["text"] == text);
    assert_eq!(
        parts.next().unwrap()["part"]["annotations"],
        json!(expected)
    );
    let items = reply.events_of("response.output_item.done").into_iter();
    let mut items = items.filter(|event| event["item"]["content"][0]["text"] == text);
    let item = items.next().unwrap()["item"].clone();
    assert_eq!(item["content"][0]["annotations"], json!(expected));
    assert_eq!(reply.part(text)["annotations"], json!(expected));
}

#[tokio::test]
async fn test_container_file_citation_is_consistent_across_stream_events() {
    let reply = read(Act::Stream(container_updates())).await;
    let text = "Download result.txt";
    assert_cited(&reply, text, &[container_note()]);
    let events = reply.events();
    let place = |kind: &str| {
        let is_it = |event: &Value| {
            let is_text = event["text"] == text || event["part"]["text"] == text;
            event["type"] == kind && (is_text || event.get("annotation").is_some())
        };
        events.iter().position(is_it).unwrap()
    };
    let note = place("response.output_text.annotation.added");
    assert!(place("response.output_text.done") < note);
    assert!(note < place("response.content_part.done"));
}

#[tokio::test]
async fn test_framework_url_citation_is_consistent_across_stream_events() {
    let say = |text: &str, note| agent_update(Some("msg"), vec![cited(text, vec![note])]);
    let mut last = say("See Python", url_note(4, 10));
    last.contents = vec![with_mode(last.contents.remove(0), MergeMode::Replace)];
    let reply = read(Act::Stream(vec![
        say("See ", source_note(0, 1)),
        say("Python", url_note(4, 10)),
        say("", url_note(4, 10)),
        last,
    ]))
    .await;
    assert_cited(&reply, "See Python", &[url(4, 10)]);
}

#[tokio::test]
async fn test_function_result_url_citations_are_consistent_across_stream_events() {
    let answer = "Python 3.13.15 is out.";
    let reply = read(Act::Stream(search_updates(answer))).await;
    assert_cited(&reply, answer, &pages(answer));
}
