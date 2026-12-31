use std::collections::HashSet;

use agent_framework_compaction::{annotate, annotate_from};
use agent_framework_core::transcript::MessageList;

use crate::support::{annotated, assistant, ids, user};

fn are_different(ids: &[String]) -> bool {
    !ids.iter().any(String::is_empty) && ids.iter().collect::<HashSet<_>>().len() == ids.len()
}

#[test]
fn test_incremental_annotation_assigns_unique_message_ids() {
    let mut list = MessageList::default();
    for turn in 0..4 {
        list.push(user(&format!("user {turn}")));
        annotate(&mut list, None);
        list.push(assistant(&format!("assistant {turn}")));
        annotate(&mut list, None);
    }
    assert_eq!(list.len(), 8);
    assert!(are_different(&ids(&list)));
}

#[test]
fn test_ensure_message_ids_avoids_existing_id_collisions() {
    let list = annotated(vec![
        user("zero"),
        assistant("one").with_id("msg_2"),
        user("two"),
    ]);
    assert_eq!(ids(&list)[1], "msg_2");
    assert!(are_different(&ids(&list)));
}

#[test]
fn test_incremental_annotation_avoids_prefix_id_collision() {
    // The first message has the id that the third one would get.
    let mut list = annotated(vec![user("zero").with_id("msg_2"), user("one")]);
    assert_eq!(ids(&list), ["msg_2", "msg_1"]);

    list.push(user("two"));
    annotate_from(&mut list, 2, None);

    assert!(are_different(&ids(&list)));
    assert_eq!(ids(&list)[0], "msg_2");
}
