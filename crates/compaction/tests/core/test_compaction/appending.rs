use agent_framework_compaction::extend;
use agent_framework_core::transcript::{CharacterEstimate, GroupKind, Tokenizer as _};

use crate::support::{
    annotated, assistant, call, counted, group, is_hidden, mark, model, reasoning, result,
    search_call, search_result, user,
};

#[test]
fn test_extend_compaction_messages_pairs_native_search_result_with_prior_call() {
    let mut list = annotated(vec![
        model(vec![reasoning("rs_1", "thinking")]),
        model(vec![search_call("fs_1", "x")]),
    ]);
    let search = group(&list, 0).to_owned();

    extend(&mut list, [model(vec![search_result("fs_1")])], None);

    assert_eq!(group(&list, 2), search);
    assert_eq!(mark(&list, 2).kind, GroupKind::ToolCall);
    assert!(mark(&list, 2).has_reasoning);
}

#[test]
fn test_extend_compaction_messages_preserves_existing_annotations_and_tokens() {
    let mut list = annotated(vec![call("c3")]);
    let old_group = group(&list, 0).to_owned();
    let old_count = CharacterEstimate.count("precomputed");
    list.entries_mut()[0]
        .marks
        .group
        .as_mut()
        .unwrap()
        .token_count = Some(old_count);

    extend(&mut list, [result("c3", "ok")], Some(&CharacterEstimate));

    assert_eq!(group(&list, 1), old_group);
    assert_eq!(mark(&list, 0).token_count, Some(old_count));
    assert!(mark(&list, 1).token_count.is_some());
}

#[test]
fn test_extend_compaction_messages_pairs_nonadjacent_result_incrementally() {
    let mut list = counted(vec![call("c4"), assistant("approval completed")]);
    let (call_group, between) = (group(&list, 0).to_owned(), group(&list, 1).to_owned());

    extend(&mut list, [result("c4", "ok")], Some(&CharacterEstimate));

    assert_eq!(
        [0, 1, 2].map(|place| group(&list, place)),
        [&call_group, &between, &call_group]
    );
    assert_eq!(mark(&list, 2).index, mark(&list, 0).index);
    assert!(mark(&list, 2).token_count.is_some());

    extend(
        &mut list,
        [assistant("final answer")],
        Some(&CharacterEstimate),
    );

    assert!(![&call_group, &between].contains(&&mark(&list, 3).id));
    assert_eq!(mark(&list, 3).index, 2);
}

#[test]
fn test_extend_compaction_messages_reincludes_excluded_declaration_for_new_result() {
    let mut list = annotated(vec![call("c5"), assistant("approval pending")]);
    list.entries_mut()[0].marks.excluded = true;

    extend(&mut list, [result("c5", "ok")], None);

    assert!(!is_hidden(&list, 0));
    assert!(!is_hidden(&list, 2));
    assert_eq!(group(&list, 2), group(&list, 0));
}

#[test]
fn test_extend_compaction_messages_preserves_adjacent_duplicate_call_pair() {
    let mut list = annotated(vec![
        call("duplicate"),
        assistant("between declarations"),
        call("duplicate"),
    ]);
    extend(&mut list, [result("duplicate", "result")], None);
    assert_ne!(group(&list, 3), group(&list, 0));
    assert_eq!(group(&list, 3), group(&list, 2));
}

#[test]
fn test_extend_compaction_messages_pairs_completed_reused_call_id_occurrence() {
    let mut list = annotated(vec![
        call("reused"),
        result("reused", "first"),
        call("reused"),
        assistant("approval completed"),
    ]);
    let second_call = group(&list, 2).to_owned();

    extend(&mut list, [result("reused", "second")], None);

    assert_eq!(group(&list, 4), second_call);
    assert_ne!(group(&list, 4), group(&list, 0));
}

#[test]
fn test_extend_compaction_messages_keeps_ambiguous_reused_call_id_unpaired() {
    let mut list = annotated(vec![call("duplicate")]);
    extend(&mut list, [assistant("between declarations")], None);
    let first_call = mark(&list, 0).clone();
    let between = group(&list, 1).to_owned();

    let more = [
        call("duplicate"),
        assistant("before result"),
        result("duplicate", "result"),
    ];
    extend(&mut list, more, None);

    assert_eq!(group(&list, 0), first_call.id);
    assert_eq!(mark(&list, 0).index, first_call.index);
    assert_eq!(group(&list, 1), between);
    assert_ne!(group(&list, 4), group(&list, 0));
    assert_ne!(group(&list, 4), group(&list, 2));
}

#[test]
fn test_append_compaction_message_annotates_new_message() {
    let mut list = annotated(vec![user("hello")]);
    extend(&mut list, [assistant("world")], None);
    assert_eq!(list.len(), 2);
    assert_ne!(group(&list, 1), "");
}
