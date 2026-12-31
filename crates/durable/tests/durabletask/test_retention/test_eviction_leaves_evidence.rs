//! The state says how much is gone.

use super::*;

#[test]
fn test_nothing_is_recorded_when_nothing_is_evicted() {
    let mut state = talk(2);
    budget(&mut state, BUDGET).unwrap();
    assert!(
        !state.json()["data"]
            .as_object()
            .unwrap()
            .contains_key("truncation")
    );
}

#[test]
fn test_eviction_is_recorded() {
    let mut state = talk(60);
    let removed = budget(&mut state, BUDGET).unwrap();
    let time = "2026-09-08T12:00:00.123456+00:00";
    let record =
        json!({"evictedMessageCount": removed, "firstEvictedAt": time, "lastEvictedAt": time});
    assert_eq!(state.json()["data"]["truncation"], record);
}

#[test]
fn test_the_count_accumulates_across_evictions() {
    let mut state = talk(60);
    let first = budget(&mut state, BUDGET).unwrap();
    for turn in 60..120 {
        let message = text(&format!("u{turn}"), "user", &"u".repeat(400));
        push(
            &mut state,
            "request",
            Some(&format!("c{turn}")),
            old(),
            &[message],
        );
    }
    let second = budget(&mut state, BUDGET).unwrap();
    assert!(second > 0);
    assert_eq!(count(&state), first + second);
}

#[test]
fn test_the_record_survives_a_round_trip() {
    let mut state = talk(60);
    budget(&mut state, BUDGET).unwrap();
    let read = SessionState::from_json(state.json().clone()).unwrap();
    assert_eq!(read, state);
    assert!(count(&read).as_u64().unwrap() > 0);
}
