//! The state of a conversation stays below its budget.

use agent_framework_durable::retention::{HIGH_WATERMARK, LOW_WATERMARK};
use agent_framework_durable::{Retention, RetentionMode, SessionState, StateBudget};
use chrono::TimeDelta;
use serde_json::{Value, json};

use crate::retention::{budget, count, edit, ids, now, old, push, refused, size, text, turns};

const BUDGET: u64 = 40_000;

/// The oldest turn is some minutes old, and there is one turn in each minute.
fn talk(count: usize) -> SessionState {
    let mut state = SessionState::new();
    minutes(&mut state, count, 400);
    state
}

fn minutes(state: &mut SessionState, count: usize, chars: usize) {
    let time = |turn: usize| now() - TimeDelta::minutes(i64::try_from(count - turn).unwrap());
    turns(state, count, chars, time);
}

fn with_count(state: &SessionState, count: i64) -> SessionState {
    let at = old().to_rfc3339();
    edit(state, |raw| {
        raw["data"]["truncation"] =
            json!({"evictedMessageCount": count, "firstEvictedAt": at, "lastEvictedAt": at});
    })
}

fn excluded(state: &SessionState, is: impl Fn(usize) -> bool) -> SessionState {
    edit(state, |raw| {
        let entries = raw["data"]["conversationHistory"].as_array_mut().unwrap();
        for (number, entry) in entries
            .iter_mut()
            .enumerate()
            .filter(|(number, _)| is(*number))
        {
            let reason = json!({"_excluded": true, "_excluded_reason": number});
            entry["messages"][0]["extensionData"] = reason;
        }
    })
}

#[test]
fn test_truncation_int64_boundary_and_overflow_leave_state_unchanged() {
    let mut state = with_count(&talk(60), i64::MAX - 1);
    let before = state.clone();
    let error = budget(&mut state, BUDGET).unwrap_err();
    assert!(error.to_string().contains("Int64"));
    assert_eq!(state, before);
}

#[test]
fn test_pressure_overflow_preserves_transcript_and_existing_truncation() {
    let mut state = with_count(&talk(60), i64::MAX);
    let before = state.clone();
    let error = budget(&mut state, BUDGET).unwrap_err();
    assert!(error.to_string().contains("Int64"));
    assert_eq!(state, before);
}

#[test]
fn test_pressure_checks_actual_increment_not_hypothetical_full_eviction() {
    let mut control = with_count(&talk(60), i64::MAX - 119);
    let removed = budget(&mut control, BUDGET).unwrap();
    assert!((1..118).contains(&removed));

    let start = i64::MAX - i64::try_from(removed).unwrap();
    let mut state = with_count(&talk(60), start);
    assert_eq!(budget(&mut state, BUDGET).unwrap(), removed);
    assert_eq!(count(&state), i64::MAX);
    assert!(size(&state) <= BUDGET * 7 / 10);
    assert_eq!(ids(&state), ids(&control));
}

mod test_retention_modes {
    use super::*;

    #[test]
    fn test_only_follow_compaction_prunes_on_write() {
        for (mode, removed) in [
            (RetentionMode::KeepAll, 0),
            (RetentionMode::FollowCompaction, 2),
        ] {
            let mut state = excluded(&talk(3), |number| number < 2);
            let done = Retention::new()
                .with_mode(mode)
                .enforce(&mut state, 0, None, now());
            assert_eq!(done.unwrap().hidden, removed);
            assert_eq!(ids(&state).len(), 6 - removed);
        }
    }

    #[test]
    fn test_the_defaults_do_not_enable_deletion() {
        assert_eq!(Retention::default().mode, RetentionMode::KeepAll);
        assert_eq!(Retention::default().budget, StateBudget::Off);
        let mut state = excluded(&talk(60), |number| number < 100);
        let before = state.clone();
        let removed = Retention::default()
            .enforce(&mut state, 1, None, now())
            .unwrap();
        assert_eq!((removed.hidden, removed.oldest), (0, 0));
        assert_eq!(state, before);
    }
}

mod test_budget_enforcement {
    use super::*;

    #[test]
    fn test_below_the_watermark_nothing_is_touched() {
        let mut state = talk(4);
        let before = state.clone();
        assert_eq!(budget(&mut state, BUDGET).unwrap(), 0);
        assert_eq!(state, before);
    }

    #[test]
    fn test_over_the_watermark_evicts_to_the_low_watermark() {
        let mut state = talk(60);
        assert!(size(&state) > BUDGET * 85 / 100);
        assert!(budget(&mut state, BUDGET).unwrap() > 0);
        assert!(size(&state) <= BUDGET * 70 / 100);
    }

    #[test]
    fn test_the_newest_turn_survives() {
        let mut state = talk(60);
        budget(&mut state, BUDGET).unwrap();
        assert!(ids(&state).ends_with(&["u59".to_owned(), "a59".to_owned()]));
    }

    #[test]
    fn test_eviction_is_hysteretic() {
        let mut state = talk(60);
        budget(&mut state, BUDGET).unwrap();
        assert_eq!(budget(&mut state, BUDGET).unwrap(), 0);
    }

    #[test]
    fn test_pressure_eviction_does_not_require_compaction_exclusions() {
        assert!(budget(&mut talk(60), BUDGET).unwrap() > 0);
    }

    #[test]
    fn test_metadata_floor_fails_without_mutating_state() {
        for turns in [0, 10] {
            let approvals = "p".repeat(2 * usize::try_from(BUDGET).unwrap());
            let mut state = edit(&talk(turns), |raw| {
                raw["data"]["session"] = json!({"state": {"pending_approvals": [approvals]}});
                raw["data"]["ingestedPositions"] = json!({"source": 7});
            });
            assert!(refused(&mut state, BUDGET, (0.85, 0.7)).floor > BUDGET);
        }
    }
}

mod test_exclusions_are_not_consent_to_delete {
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
}

mod test_single_oversized_turn {
    use super::*;

    #[test]
    fn test_the_current_turn_is_never_evicted() {
        let mut state = SessionState::new();
        minutes(&mut state, 1, 80_000);
        let error = refused(&mut state, BUDGET, (0.85, 0.7));
        assert_eq!(error.floor, size(&state));
        assert_eq!(ids(&state), ["u0", "a0"]);
    }

    #[test]
    fn test_an_oversized_newest_turn_does_not_take_the_history_with_it() {
        let mut state = edit(&talk(10), |raw| {
            let last = &mut raw["data"]["conversationHistory"][19]["messages"][0];
            *last = text("a9", "assistant", &"a".repeat(80_000));
        });
        refused(&mut state, BUDGET, (0.85, 0.7));
    }
}

mod test_a_response_is_not_evicted_before_its_caller_reads_it {
    use super::*;

    fn young(state: &SessionState, is: impl Fn(usize) -> bool) -> SessionState {
        edit(state, |raw| {
            let entries = raw["data"]["conversationHistory"].as_array_mut().unwrap();
            for (_, entry) in entries
                .iter_mut()
                .enumerate()
                .filter(|(number, _)| is(*number))
            {
                entry["createdAt"] = now().to_rfc3339().into();
            }
        })
    }

    #[test]
    fn test_a_recent_response_is_not_evicted() {
        let mut state = young(&talk(60), |number| (2..4).contains(&number));
        assert!(budget(&mut state, BUDGET).unwrap() > 0);
        assert_eq!(ids(&state)[..2], ["u1", "a1"]);
    }

    #[test]
    fn test_an_old_response_is_still_evictable() {
        let mut state = talk(60);
        assert!(budget(&mut state, BUDGET).unwrap() > 0);
        assert!(
            state
                .entries()
                .all(|entry| entry.correlation_id() != Some("c0"))
        );
    }

    #[test]
    fn test_capacity_failure_preserves_every_recent_response() {
        let mut state = young(&talk(60), |_| true);
        let error = refused(&mut state, BUDGET, (0.85, 0.7));
        assert_eq!(error.floor, size(&state));
    }

    #[test]
    fn test_a_failed_turn_is_protected_too() {
        let mut state = SessionState::new();
        let failure = text("err0", "assistant", "it broke");
        push(&mut state, "errorResponse", Some("boom"), now(), &[failure]);
        minutes(&mut state, 60, 400);
        assert!(budget(&mut state, BUDGET).unwrap() > 0);
        assert_eq!(ids(&state)[0], "err0");
    }
}

mod test_the_budget_does_not_assume_prose {
    use super::*;
    use crate::retention::{call, respond, result};

    fn tools(turns: usize) -> SessionState {
        let mut state = SessionState::new();
        for turn in 0..turns {
            let (question, answer) = (format!("q{turn}"), format!("r{turn}"));
            let id = format!("call{turn}");
            let mut answer = result(false, &answer, &id);
            answer
                .contents
                .extend(agent_framework_core::types::Message::user("r".repeat(400)).contents);
            respond(
                &mut state,
                &format!("c{turn}"),
                [call(false, &question, &id, 400), answer],
            );
        }
        state
    }

    #[test]
    fn test_a_tool_only_history_keeps_roughly_what_prose_keeps() {
        let (mut prose, mut tools) = (talk(40), tools(40));
        budget(&mut prose, 20_000).unwrap();
        budget(&mut tools, 20_000).unwrap();
        let (prose, tools) = (ids(&prose).len(), ids(&tools).len());
        assert!(tools > 2);
        assert!(prose.abs_diff(tools) <= prose / 2, "{prose} and {tools}");
    }

    #[test]
    fn test_a_tool_only_history_is_evicted_down_to_the_watermark() {
        let mut state = tools(40);
        assert!(budget(&mut state, 20_000).unwrap() > 0);
        assert!(size(&state) <= 14_000);
    }
}

mod test_the_agents_instructions_survive_the_budget {
    use super::*;

    fn with_system() -> SessionState {
        let mut state = SessionState::new();
        let system = text("system-0", "system", &"S".repeat(400));
        push(
            &mut state,
            "request",
            Some("system-anchor"),
            old(),
            &[system],
        );
        minutes(&mut state, 30, 400);
        state
    }

    #[test]
    fn test_the_system_message_survives_a_comfortable_budget() {
        let mut state = with_system();
        budget(&mut state, 40_000).unwrap();
        assert_eq!(ids(&state)[0], "system-0");
    }

    #[test]
    fn test_the_system_message_survives_a_tight_budget() {
        let mut state = with_system();
        assert!(budget(&mut state, 6_000).unwrap() > 0);
        assert_eq!(ids(&state)[0], "system-0");
    }

    #[test]
    fn test_the_system_message_survives_a_budget_it_cannot_fit() {
        let mut state = with_system();
        refused(&mut state, 1_500, (0.85, 0.7));
        assert_eq!(ids(&state)[0], "system-0");
    }

    #[test]
    fn test_ordinary_messages_are_still_evicted_around_it() {
        let mut state = with_system();
        let removed = budget(&mut state, 6_000).unwrap();
        assert_eq!(ids(&state).len(), 61 - removed);
        assert_eq!(ids(&state)[0], "system-0");
        assert!(!ids(&state).contains(&"u0".to_owned()));
    }
}

mod test_eviction_leaves_evidence {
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
}

mod test_state_shape {
    use super::*;

    #[test]
    fn test_bare_transcript_entries_emptied_by_eviction_are_removed() {
        let mut state = talk(60);
        let removed = budget(&mut state, BUDGET).unwrap();
        assert!(removed > 0);
        assert_eq!(state.message_count(), 120 - removed);
        assert!(
            state
                .entries()
                .all(|entry| entry.stored_messages().count() == 1)
        );
    }

    #[test]
    fn test_state_still_round_trips() {
        let mut state = talk(60);
        budget(&mut state, BUDGET).unwrap();
        let saved = serde_json::to_vec(state.json()).unwrap();
        let read = SessionState::from_json(serde_json::from_slice(&saved).unwrap()).unwrap();
        assert_eq!(ids(&read), ids(&state));
    }

    #[test]
    fn test_nothing_is_evicted_from_an_empty_conversation() {
        assert_eq!(budget(&mut SessionState::new(), BUDGET).unwrap(), 0);
    }
}

#[test]
fn test_watermarks_leave_room_to_work() {
    const { assert!(0.0 < LOW_WATERMARK && LOW_WATERMARK < HIGH_WATERMARK && HIGH_WATERMARK < 1.0) };
    Retention::new().check().unwrap();
}
