use agent_framework_compaction::{ToolResultCompactionStrategy, annotate, visible_tokens};
use agent_framework_core::transcript::{CharacterEstimate, Entry, MessageList};
use agent_framework_core::types::{Content, Message, Role};
use serde_json::json;

use crate::support::{
    annotated, assistant, call, compact, counted, is_hidden, mcp_call_with_result, model,
    named_call, result, texts, user, visible,
};

/// The letters that a short text can have.
const LIMIT: usize = 4096;

async fn collapse(keep_last: usize, list: &mut MessageList) -> bool {
    compact(&ToolResultCompactionStrategy::new(keep_last), list).await
}

fn is_short(text: &str) -> bool {
    text.starts_with("[Tool results:")
}

/// The short texts that the model sees.
fn short_texts(list: &MessageList) -> Vec<String> {
    texts(list)
        .into_iter()
        .filter(|text| is_short(text))
        .collect()
}

fn summary(list: &MessageList) -> &Entry {
    list.entries()
        .iter()
        .find(|entry| is_short(&entry.message.text()))
        .unwrap()
}

fn has_tool_message(list: &MessageList) -> bool {
    visible(list)
        .iter()
        .any(|message| message.role == Role::TOOL)
}

fn two_calls() -> MessageList {
    annotated(vec![
        user("u"),
        call("call-1"),
        result("call-1", "r1"),
        call("call-2"),
        result("call-2", "r2"),
        assistant("done"),
    ])
}

fn one_call() -> MessageList {
    annotated(vec![
        user("u"),
        call("c1"),
        result("c1", "r1"),
        assistant("done"),
    ])
}

fn weather_and_docs(docs: &str) -> Vec<Message> {
    let calls = [("c1", "get_weather"), ("c2", "search_docs")];
    vec![
        user("u"),
        model(
            calls
                .map(|(id, name)| Content::function_call(id, name, "{}"))
                .to_vec(),
        ),
        result("c1", "sunny"),
        result("c2", docs),
        assistant("done"),
    ]
}

#[tokio::test]
async fn test_tool_result_compaction_preserves_hosted_search_result() {
    let query = json!({"query": "agent framework"})
        .as_object()
        .cloned()
        .unwrap();
    let found = "Found the Agent Framework documentation.";
    let mut list = annotated(vec![
        user("find docs"),
        model(vec![Content::search_call("search-1", "web_search", query)]),
        Message::tool(vec![Content::search_result(
            "search-1",
            "web_search",
            found,
        )]),
        assistant("done"),
    ]);
    assert!(collapse(0, &mut list).await);
    let texts = short_texts(&list);
    assert_eq!(texts.len(), 1);
    assert!(texts[0].contains("web_search: Found the Agent Framework documentation."));
    assert!(!texts[0].contains("no results"));
}

#[tokio::test]
async fn test_tool_result_compaction_collapses_old_groups_into_summary() {
    let mut list = two_calls();
    assert!(collapse(1, &mut list).await);
    let texts = short_texts(&list);
    assert_eq!(texts.len(), 1);
    assert!(texts[0].contains("r1"));
    assert!(has_tool_message(&list));
}

#[tokio::test]
async fn test_tool_result_compaction_is_idempotent_after_summary_insertion() {
    let mut list = two_calls();
    assert!(collapse(1, &mut list).await);
    let groups = |list: &MessageList| {
        summary(list)
            .marks
            .group
            .as_ref()
            .unwrap()
            .summary_of_groups
            .clone()
    };
    let first = groups(&list);
    assert_eq!(first.len(), 1);

    annotate(&mut list, None);
    assert!(!collapse(1, &mut list).await);

    let all = list
        .entries()
        .iter()
        .filter(|entry| is_short(&entry.message.text()));
    assert_eq!(all.count(), 1);
    assert_eq!(groups(&list), first);
    assert!(has_tool_message(&list));
}

#[tokio::test]
async fn test_tool_result_compaction_zero_collapses_all() {
    let mut list = two_calls();
    assert!(collapse(0, &mut list).await);
    assert_eq!(short_texts(&list).len(), 2);
    assert!(!has_tool_message(&list));
}

#[tokio::test]
async fn test_tool_result_compaction_no_change_when_within_limit() {
    let mut list = annotated(vec![user("u"), call("call-1"), result("call-1", "r1")]);
    assert!(!collapse(1, &mut list).await);
}

#[tokio::test]
async fn test_tool_result_compaction_preserves_tool_results_in_summary() {
    let mut list = annotated(weather_and_docs("found 3 docs"));
    collapse(0, &mut list).await;
    let texts = short_texts(&list);
    assert_eq!(texts.len(), 1);
    assert!(texts[0].contains("sunny"));
    assert!(texts[0].contains("found 3 docs"));
}

#[tokio::test]
async fn test_tool_result_compaction_bounds_large_summary_payload() {
    let line = "line contents\n";
    let large = format!(
        "file-start\n{}file-end",
        line.repeat(LIMIT / line.len() + 1)
    );
    let mut list = annotated(vec![
        user("read the file"),
        named_call("c1", "read_file", json!({})),
        result("c1", &large),
        assistant("done"),
    ]);
    collapse(0, &mut list).await;
    let text = short_texts(&list).remove(0);
    assert!(!text.contains(&large));
    assert!(text.contains("file-start"));
    assert!(!text.contains("file-end"));
    assert!(text.contains("[truncated]"));
    assert!(text.chars().count() <= LIMIT);
    assert!(text.len() < large.len());
}

#[tokio::test]
async fn test_tool_result_compaction_does_not_restore_excluded_results() {
    let mut list = counted(weather_and_docs(&"excluded payload ".repeat(2_000)));
    list.entries_mut()[3].marks.exclude("test");
    let id = |entry: &Entry| entry.message.message_id.clone().unwrap();
    let originals: Vec<_> = list.entries()[1..4].iter().map(id).collect();
    let before = visible_tokens(&list);

    collapse(0, &mut list).await;
    annotate(&mut list, Some(&CharacterEstimate));

    let summary = summary(&list);
    assert_eq!(summary.message.text(), "[Tool results: get_weather: sunny]");
    assert!(visible_tokens(&list) < before);
    let mark = summary.marks.group.as_ref().unwrap();
    assert_eq!(mark.summary_of_messages, originals);
    let excluded = list
        .entries()
        .iter()
        .find(|entry| id(entry) == originals[2])
        .unwrap();
    let by = excluded
        .marks
        .group
        .as_ref()
        .unwrap()
        .summarized_by
        .as_ref();
    assert_eq!(by, Some(&id(summary)));
}

#[tokio::test]
async fn test_tool_result_compaction_bidirectional_tracing() {
    let mut list = one_call();
    collapse(0, &mut list).await;
    let summary = summary(&list);
    let id = summary.message.message_id.clone().unwrap();
    let mark = summary.marks.group.as_ref().unwrap();
    assert_eq!(mark.summary_of_messages.len(), 2);
    assert_eq!(mark.summary_of_groups.len(), 1);
    assert_ne!(mark.id, "");
    assert!(!summary.is_excluded());
    let covered: Vec<_> = list
        .entries()
        .iter()
        .filter(|entry| entry.is_excluded())
        .collect();
    assert_eq!(covered.len(), 2);
    for entry in covered {
        assert_eq!(
            entry.marks.group.as_ref().unwrap().summarized_by.as_ref(),
            Some(&id)
        );
    }
}

#[tokio::test]
async fn test_tool_result_compaction_summary_has_full_annotations() {
    let mut list = one_call();
    collapse(0, &mut list).await;
    let place = list
        .entries()
        .iter()
        .position(|entry| is_short(&entry.message.text()))
        .unwrap();
    let mark = list.entries()[place].marks.group.as_ref().unwrap();
    assert_ne!(mark.id, "");
    assert!(!mark.has_reasoning);
    assert_ne!(mark.summary_of_messages, [""; 0]);
    assert!(!is_hidden(&list, place));
}

#[tokio::test]
async fn test_tool_result_compaction_summarizes_mcp_tool_results() {
    let mut list = annotated(vec![
        user("hello"),
        mcp_call_with_result("mcp_1", "found 10 cats"),
        assistant("I found cats."),
        call("c1"),
        result("c1", "new result"),
    ]);
    assert!(collapse(1, &mut list).await);
    assert_eq!(
        short_texts(&list),
        ["[Tool results: search: found 10 cats]"]
    );
}

#[tokio::test]
async fn test_tool_result_compaction_multiple_groups_combined() {
    let city = |id: &str, name: &str, city: &str| {
        Content::function_call(id, name, json!({"city": city}).to_string())
    };
    let mut list = annotated(vec![
        user("Compare weather in London, Paris, and Tokyo"),
        model(vec![city("c1", "get_weather", "London")]),
        result(
            "c1",
            r#"{"temp":12,"condition":"cloudy","wind":"NW 15km/h"}"#,
        ),
        assistant("London is cloudy at 12°C."),
        model(vec![
            city("c2", "get_weather", "Paris"),
            city("c3", "search_hotels", "Paris"),
        ]),
        result("c2", r#"{"temp":18,"condition":"sunny"}"#),
        result("c3", "Grand Hotel (€120), Le Petit (€85)"),
        assistant("Paris is sunny at 18°C. Found 2 hotels."),
        model(vec![city("c4", "get_weather", "Tokyo")]),
        result("c4", r#"{"temp":22,"condition":"rainy"}"#),
        assistant("Tokyo is rainy at 22°C."),
    ]);
    let tokyo = [8, 9].map(|place| list.entries()[place].message.as_ref().clone());

    assert!(collapse(1, &mut list).await);

    let left = visible(&list);
    assert_eq!(left[0].role, Role::USER);
    assert_eq!(left[5..7], tokyo);
    assert_eq!(
        texts(&list)[1..],
        [
            r#"[Tool results: get_weather: {"temp":12,"condition":"cloudy","wind":"NW 15km/h"}]"#,
            "London is cloudy at 12°C.",
            "[Tool results: get_weather: {\"temp\":18,\"condition\":\"sunny\"}; \
             search_hotels: Grand Hotel (€120), Le Petit (€85)]",
            "Paris is sunny at 18°C. Found 2 hotels.",
            "",
            "",
            "Tokyo is rainy at 22°C.",
        ]
    );
}
