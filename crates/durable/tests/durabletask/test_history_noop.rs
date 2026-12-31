//! What has no effect must change nothing.

use std::time::Duration;

use agent_framework_durable::SessionState;
use agent_framework_durable::state::StoredResponse;
use chrono::TimeDelta;
use serde_json::json;

use crate::history::{answer, work};
use crate::retention::{now, old, push, text};

#[test]
fn test_flush_preserves_empty_metadata_presence_and_applies_real_clear() {
    for clears in [false, true] {
        for own in [
            None,
            Some(json!({})),
            Some(json!({"trace": {"tags": [null]}})),
        ] {
            let mut message = text("one", "user", "text");
            if let Some(own) = &own {
                message["extensionData"] = own.clone();
            }
            let mut state = SessionState::new();
            push(&mut state, "request", None, old(), &[message]);
            let before = crate::history::rows(&state);
            work(&mut state, |messages| {
                if clears {
                    messages[0]
                        .additional_properties
                        .retain(|key, _| key == "_durable_id");
                }
            });
            let mut expected = before;
            if clears && own.is_some_and(|own| own != json!({})) {
                expected[0].as_object_mut().unwrap().remove("extensionData");
            }
            assert_eq!(crate::history::rows(&state), expected);
        }
    }
}

#[test]
fn test_noop_delivery_keeps_map_and_record_identity() {
    let mut state = SessionState::new();
    let window = Duration::from_mins(1);
    let stored = |text| StoredResponse::new(&answer(text), None).unwrap();
    assert!(state.record("c", &stored("answer"), window, now()).unwrap());
    let before = state.clone();
    assert!(
        !state
            .record("c", &stored("another"), window, now())
            .unwrap()
    );
    assert_eq!(state.expire(now() + TimeDelta::seconds(1)).unwrap(), 0);
    assert_eq!(state, before);
}
