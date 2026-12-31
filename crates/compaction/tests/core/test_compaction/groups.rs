use agent_framework_compaction::{SlidingWindowStrategy, annotate_from, extend};
use agent_framework_core::transcript::{CharacterEstimate, GroupKind};
use agent_framework_core::types::{Content, Message};
use serde_json::json;

use crate::support::{
    annotated, assistant, call, compact, group, hidden, is_hidden, mark, mcp_call, model,
    reasoning, reasoning_and_calls, result, search_call, search_result, system, user,
};

#[test]
fn test_group_annotations_keep_tool_call_and_tool_result_atomic() {
    let list = annotated(vec![
        user("hello"),
        call("c1"),
        result("c1", "ok"),
        assistant("final"),
    ]);
    assert_eq!(group(&list, 1), group(&list, 2));
    assert_ne!(group(&list, 1), group(&list, 0));
}

#[test]
fn test_group_annotations_include_reasoning_in_tool_call_group() {
    let list = annotated(vec![reasoning_and_calls(&["c2"]), result("c2", "ok")]);
    assert_eq!(group(&list, 1), group(&list, 0));
    assert!(mark(&list, 0).has_reasoning);
    assert_eq!(mark(&list, 0).kind, GroupKind::ToolCall);
}

#[test]
fn test_group_annotations_keep_native_search_call_and_result_atomic() {
    let list = annotated(vec![
        user("older turn"),
        model(vec![reasoning("rs_1", "thinking")]),
        model(vec![search_call("fs_1", "x")]),
        model(vec![search_result("fs_1")]),
        user("next turn"),
    ]);
    let search = group(&list, 1);
    assert_eq!([group(&list, 2), group(&list, 3)], [search; 2]);
    assert_eq!(mark(&list, 3).kind, GroupKind::ToolCall);
    assert!(mark(&list, 3).has_reasoning);
    assert_ne!(group(&list, 0), search);
    assert_ne!(group(&list, 4), search);
}

#[test]
fn test_group_annotations_keep_search_results_unpaired_when_call_id_is_ambiguous() {
    let list = annotated(vec![
        model(vec![search_call("fs_1", "x")]),
        assistant("between declarations"),
        model(vec![search_call("fs_1", "x")]),
        model(vec![search_result("fs_1")]),
    ]);
    assert_ne!(group(&list, 3), group(&list, 0));
    assert_ne!(group(&list, 3), group(&list, 2));
}

#[tokio::test]
async fn test_incremental_annotation_keeps_interleaved_search_pairs_atomic() {
    let mut list = annotated(vec![
        model(vec![reasoning("rs_A", "reasoning A")]),
        model(vec![search_call("fs_A", "A")]),
        model(vec![search_call("fs_B", "B")]),
        model(vec![search_result("fs_A")]),
        model(vec![search_result("fs_B")]),
    ]);
    let (first, second) = (group(&list, 0).to_owned(), group(&list, 2).to_owned());

    list.push(user("next turn"));
    annotate_from(&mut list, 5, None);

    assert_ne!(first, second);
    assert_eq!(
        [0, 1, 3].map(|place| group(&list, place)),
        [first.as_str(); 3]
    );
    assert_eq!(
        [2, 4].map(|place| group(&list, place)),
        [second.as_str(); 2]
    );
    assert!(mark(&list, 3).has_reasoning);

    compact(&SlidingWindowStrategy::new(2).unwrap(), &mut list).await;
    assert_eq!(hidden(&list), [true, true, false, true, false, false]);
}

#[test]
fn test_group_annotations_handle_same_message_reasoning_and_function_calls() {
    let list = annotated(vec![
        user("hello"),
        reasoning_and_calls(&["c1", "c2"]),
        result("c1", "ok1"),
        result("c2", "ok2"),
        assistant("final"),
    ]);
    assert_eq!([group(&list, 2), group(&list, 3)], [group(&list, 1); 2]);
    assert_eq!(mark(&list, 1).kind, GroupKind::ToolCall);
    assert!(mark(&list, 1).has_reasoning);
}

#[test]
fn test_group_annotations_keep_computer_call_result_and_reasoning_atomic() {
    for screenshot in [Some(Content::data(b"image", "image/png")), None] {
        let click = json!({"type": "click", "x": 1, "y": 2});
        let action = Content::computer_call("cu_1", "call_1", vec![click]).unwrap();
        let mut list = annotated(vec![
            model(vec![reasoning("rs_1", "navigate"), action]),
            assistant("action approved"),
        ]);
        let first = group(&list, 0).to_owned();
        let answer = Content::computer_result("call_1", screenshot).unwrap();
        let answer = Message::tool(vec![answer]);
        extend(&mut list, [answer], Some(&CharacterEstimate));

        assert_eq!(mark(&list, 0).kind, GroupKind::ToolCall);
        assert_eq!(group(&list, 2), first);
        assert!(mark(&list, 2).has_reasoning);
        assert_ne!(group(&list, 1), first);
    }
}

#[tokio::test]
async fn test_sliding_window_keeps_reasoning_and_mcp_call_atomic() {
    let mut list = annotated(vec![
        system("system"),
        model(vec![reasoning("rs_1", "thinking")]),
        model(vec![mcp_call("mcp_1")]),
        assistant("answer"),
        user("follow up"),
    ]);
    compact(&SlidingWindowStrategy::new(3).unwrap(), &mut list).await;
    assert!(!is_hidden(&list, 1));
    assert!(!is_hidden(&list, 2));
    assert_eq!(group(&list, 1), group(&list, 2));
}

#[test]
fn test_group_annotations_keep_reasoning_with_hosted_tool_calls() {
    let calls = [
        Content::code_interpreter_call("ci_1", Vec::new()),
        Content::shell_call("sh_1", ["echo hi"]),
        Content::image_generation_call("img_1"),
    ];
    for hosted in calls {
        let list = annotated(vec![
            model(vec![reasoning("rs_1", "thinking")]),
            model(vec![hosted]),
            assistant("answer"),
        ]);
        assert_eq!(group(&list, 0), group(&list, 1));
        assert_eq!(mark(&list, 0).kind, GroupKind::ToolCall);
        assert!(mark(&list, 0).has_reasoning);
    }
}
