//! What compaction hides stays in the state.

use super::*;

fn marks(state: &SessionState) -> Vec<Value> {
    let messages = state.entries().flat_map(|entry| entry.stored_messages());
    let marked = messages.filter(|message| message.is_excluded());
    marked
        .map(|message| message.json()["extensionData"].clone())
        .collect()
}

#[test]
fn test_a_user_s_exclusions_survive_eviction() {
    let mut state = excluded(&talk(60), |number| number >= 114);
    let before = marks(&state);
    assert!(budget(&mut state, BUDGET).unwrap() > 0);
    assert_eq!(before.len(), 6);
    assert_eq!(marks(&state), before);
}

#[test]
fn test_eviction_is_not_limited_to_what_compaction_excluded() {
    let mut state = excluded(&talk(60), |number| number < 110);
    assert!(budget(&mut state, BUDGET).unwrap() > 0);
}

#[test]
fn test_every_surviving_exclusion_keeps_its_annotation() {
    let state = excluded(&talk(60), |number| number >= 60);
    let mut smaller = state.clone();
    let removed = budget(&mut smaller, BUDGET).unwrap();
    assert!(removed > 60);
    let (all, left) = (marks(&state), marks(&smaller));
    assert!(left.len() > 10);
    assert!(all.ends_with(&left));
    assert_eq!(left.len(), ids(&smaller).len());
}
