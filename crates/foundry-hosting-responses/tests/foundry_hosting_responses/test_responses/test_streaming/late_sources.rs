//! Sources that wait for the last text, also over a restart.

use agent_framework_core::types::{Annotation, Content, JsonMap};
use agent_framework_foundry_hosting_responses::testkit::Tracker;
use agent_framework_testkit::{Logs, agent_update};
use serde_json::{Value, json};

use crate::support::cites::{
    DOCS, cited, container_file, container_note, page, pages, result_with, search_result, url,
    url_note, url_of,
};
use crate::support::{call, map, of_type, text};

fn add(tracker: &mut Tracker, content: &Content) {
    tracker.add(content, None, None).unwrap();
}

/// Writes a text and gives its sources.
fn say(tracker: &mut Tracker, words: &str, is_last: bool) -> Vec<Value> {
    tracker.events();
    tracker.add(&text(words), Some(words), None).unwrap();
    tracker.close(is_last);
    notes(tracker)
}

fn notes(tracker: &mut Tracker) -> Vec<Value> {
    let events = tracker.events();
    let notes = of_type(&events, "response.output_text.annotation.added").into_iter();
    notes.map(|event| event["annotation"].clone()).collect()
}

fn urls(notes: &[Value]) -> Vec<&str> {
    notes.iter().map(|it| it["url"].as_str().unwrap()).collect()
}

/// The result of a search with these pages.
fn result(call_id: &str, pages: Vec<Annotation>) -> Content {
    result_with(call_id, vec![cited("Result", pages)])
}

#[test]
fn test_pending_url_citations_survive_recovery_and_are_discarded_at_completion() {
    let mut tracker = Tracker::new("resp_url_citations");
    add(&mut tracker, &call("call_1", "web_search", json!({})));
    add(&mut tracker, &search_result("call_1"));
    tracker.close(false);

    let mut tracker = tracker.restart().unwrap();
    assert_eq!(say(&mut tracker, "Checking.", false), [] as [Value; 0]);
    assert_eq!(say(&mut tracker, "Done.", true), pages("Done."));

    add(&mut tracker, &search_result("call_2"));
    tracker.drop_sources();
    let mut tracker = tracker.restart().unwrap();
    assert_eq!(say(&mut tracker, "Later.", true), [] as [Value; 0]);
}

#[test]
fn test_pending_sources_deduplicate_across_final_message_parts_only() {
    for cites_already in [false, true] {
        let mut tracker = Tracker::new("resp_multipart_citations");
        add(&mut tracker, &cited("Interim", vec![url_note(0, 6)]));
        tracker.close(false);
        add(&mut tracker, &search_result("call_1"));
        tracker.events();
        let first = if cites_already {
            cited("First", vec![url_note(0, 6)])
        } else {
            text("First")
        };
        let last = agent_update(Some("final"), vec![first, text(" final")]);
        tracker.add_message(&last).unwrap();
        tracker.close(true);
        let docs = url_of(DOCS, "What's New", 6, 6);
        let (first, second) = if cites_already {
            (vec![url(0, 6)], vec![docs])
        } else {
            (vec![], pages(" final"))
        };
        let all: Vec<Value> = first.iter().chain(&second).cloned().collect();
        assert_eq!(notes(&mut tracker), all);
        let message = tracker.items().pop().unwrap();
        assert_eq!(message["content"][0]["annotations"], json!(first));
        assert_eq!(message["content"][1]["annotations"], json!(second));
    }
}

fn numbered(numbers: impl Iterator<Item = usize>, size: usize) -> Vec<Annotation> {
    let title = "T".repeat(size);
    numbers
        .map(|number| page(&format!("https://example.test/{number}"), &title))
        .collect()
}

#[test]
fn test_pending_source_limits_apply_across_results_and_recovery() {
    let logs = Logs::start();
    let mut tracker = Tracker::new("resp_source_limits");
    let mut first = numbered(0..60, 1);
    first.push(page("https://example.test/too-large", &"x".repeat(70_000)));
    add(&mut tracker, &result("call_1", first));
    let mut tracker = tracker.restart().unwrap();
    add(&mut tracker, &result("call_2", numbered(60..120, 1)));
    let notes = say(&mut tracker, "Done.", true);
    assert_eq!(notes.len(), 100);
    assert_eq!(urls(&notes)[99], "https://example.test/99");
    let warnings = logs.warnings();
    let is_skip = |line: &String| line.contains("excess sources were skipped");
    assert!(warnings.iter().any(is_skip), "{warnings:?}");
}

#[test]
fn test_pending_source_byte_limit_counts_utf8_and_skips_oversized_entries() {
    // A globe has four bytes, so 16,000 of them leave room for one small page and not for a middle one.
    let globes = "🌎".repeat(16_000);
    let pages = vec![
        page("https://x", &globes),
        page("https://y", &"y".repeat(2_000)),
        page("https://z", "z"),
    ];
    let mut tracker = Tracker::new("resp_source_bytes");
    add(&mut tracker, &result("call_1", pages));
    let mut tracker = tracker.restart().unwrap();
    let notes = say(&mut tracker, "Done.", true);
    assert_eq!(urls(&notes), ["https://x", "https://z"]);
}

#[test]
fn test_recovery_bounds_previously_persisted_sources() {
    let page =
        |number: usize| json!({"url": format!("https://example.test/{number}"), "title": "T"});
    let mut stored: JsonMap = Tracker::new("resp_oversized_source_snapshot").stored();
    let pages: Vec<Value> = (0..101).map(page).collect();
    let notes = json!({"internal_metadata": {"_foundry_pending_url_citations": pages}});
    stored.extend(map(notes));
    let mut tracker = Tracker::restored("resp_oversized_source_snapshot", stored).unwrap();
    let notes = say(&mut tracker, "Done.", true);
    assert_eq!(notes.len(), 100);
    assert_eq!(urls(&notes)[99], "https://example.test/99");
}

#[test]
fn test_pending_container_file_citation_survives_tracker_recovery() {
    let mut tracker = Tracker::new("resp_container_file");
    add(&mut tracker, &call("call_1", "code_interpreter", json!({})));
    let file = container_file("call_1", "cntr_123", "cfile_123", "result.txt");
    add(&mut tracker, &file);
    tracker.close(false);
    let mut tracker = tracker.restart().unwrap();
    let notes = say(&mut tracker, "Download result.txt", false);
    assert_eq!(notes, [container_note()]);
    let last = tracker.items().pop().unwrap();
    assert_eq!(last["content"][0]["annotations"], json!([container_note()]));
}
