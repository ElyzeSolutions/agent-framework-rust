//! A call and its results stay or go together, also when a call id comes back.

use agent_framework_core::types::{Message, Role};
use agent_framework_durable::SessionState;
use agent_framework_durable::state::Entry;

use crate::retention::{
    KINDS, call, count, hide, ids, press, prune, refused, request, respond, result, size,
};

const TIGHT: (f64, f64) = (1.0, 0.9);
const ROLES: [&str; 5] = ["user", "assistant", "system", "developer", "tool"];

fn role(name: &str) -> Role {
    serde_json::from_value(name.into()).unwrap()
}

fn stays(state: &mut SessionState, is_eager: bool) {
    let before = state.clone();
    if is_eager {
        assert_eq!(prune(state), 0);
        assert_eq!(*state, before);
    } else {
        assert!(refused(state, 3_000, TIGHT).floor > 8_000);
    }
}

fn goes(state: &mut SessionState, is_eager: bool, messages: usize) {
    let budget = size(state) - 1;
    let removed = if is_eager {
        prune(state)
    } else {
        press(state, budget, (1.0, 0.99)).unwrap()
    };
    assert_eq!(removed, messages);
    assert_eq!(count(state), messages);
}

#[test]
fn test_overlapping_declarations_cannot_be_discharged_by_reused_id() {
    for (hosted, is_eager) in both() {
        for (is_one, results) in [(false, 1), (false, 2), (true, 1), (true, 2)] {
            let mut calls = vec![call(hosted, "old-pending", "shared", 8_000)];
            let newer = call(hosted, "newer-call", "shared", 0);
            if is_one {
                calls[0].contents.extend(newer.contents);
            } else {
                calls.push(newer);
            }
            let mut results: Vec<_> = (0..results)
                .map(|number| result(hosted, &format!("result-{number}"), "shared"))
                .collect();
            if is_eager {
                hide(calls.iter_mut().chain(&mut results));
            }
            let mut state = SessionState::new();
            respond(&mut state, "old", [calls.remove(0)]);
            respond(&mut state, "newer", [calls, results].concat());
            request(&mut state, "current");
            stays(&mut state, is_eager);
        }
    }
}

/// Functions here and tools of a server, each for hidden messages and for a full state.
fn both() -> impl Iterator<Item = (bool, bool)> {
    KINDS
        .into_iter()
        .flat_map(|hosted| [(hosted, false), (hosted, true)])
}

#[test]
fn test_completed_sequential_reuse_is_not_pinned_by_later_pending_call() {
    for (hosted, is_eager) in both() {
        for results in [1, 2] {
            let mut turn = vec![call(hosted, "completed-call", "shared", 8_000)];
            turn.extend(
                (0..results).map(|number| result(hosted, &format!("result-{number}"), "shared")),
            );
            let mut pending = call(hosted, "pending", "shared", 0);
            if is_eager {
                hide(turn.iter_mut().chain([&mut pending]));
            }
            let mut state = SessionState::new();
            respond(&mut state, "old", turn);
            respond(&mut state, "pending", [pending]);
            request(&mut state, "current");
            let before = state.entries().nth(1).map(|entry| entry.json().clone());
            let removed = if is_eager {
                prune(&mut state)
            } else {
                press(&mut state, 3_000, TIGHT).unwrap()
            };
            assert_eq!(removed, 1 + results);
            assert_eq!(ids(&state), ["pending", "current"]);
            assert_eq!(
                state.entries().next().map(|entry| entry.json().clone()),
                before
            );
            assert_eq!(count(&state), removed);
        }
    }
}

#[test]
fn test_equal_ids_in_different_tool_families_do_not_complete_each_other() {
    for (hosted, is_eager) in both() {
        let mut pending = call(hosted, "pending", "shared", 0);
        let mut completed = [
            call(!hosted, "completed", "shared", 8_000),
            result(!hosted, "result", "shared"),
        ];
        if is_eager {
            hide(completed.iter_mut().chain([&mut pending]));
        }
        let mut state = SessionState::new();
        respond(&mut state, "pending", [pending]);
        respond(&mut state, "completed", completed);
        request(&mut state, "current");
        goes(&mut state, is_eager, 2);
        assert_eq!(ids(&state), ["pending", "current"]);
    }
}

#[test]
fn test_completed_old_pair_evicts_atomically_without_sacrificing_gap() {
    for (hosted, is_eager) in both() {
        for shape in ["same-message", "adjacent", "gap"] {
            let mut call = call(hosted, "call", "shared", 8_000);
            let mut result = result(hosted, "result", "shared");
            if is_eager {
                hide([&mut call, &mut result]);
            }
            let mut state = SessionState::new();
            let mut removed = 2;
            match shape {
                "same-message" => {
                    call.contents.extend(result.contents);
                    respond(&mut state, "old", [call]);
                    removed = 1;
                }
                "adjacent" => respond(&mut state, "old", [call, result]),
                _ => {
                    respond(&mut state, "call", [call]);
                    request(&mut state, "gap");
                    respond(&mut state, "result", [result]);
                }
            }
            request(&mut state, "current");
            goes(&mut state, is_eager, removed);
            assert_eq!(
                ids(&state),
                if shape == "gap" {
                    &["gap", "current"][..]
                } else {
                    &["current"]
                }
            );
        }
    }
}

#[test]
fn test_eager_included_partner_preserves_entire_pair() {
    for hosted in KINDS {
        for is_call_hidden in [false, true] {
            let mut call = call(hosted, "call", "shared", 8_000);
            let mut result = result(hosted, "result", "shared");
            hide([if is_call_hidden {
                &mut call
            } else {
                &mut result
            }]);
            let mut state = SessionState::new();
            respond(&mut state, "call", [call]);
            request(&mut state, "gap");
            respond(&mut state, "result", [result]);
            request(&mut state, "current");
            stays(&mut state, true);
        }
    }
}

#[test]
fn test_pressure_preserves_declaration_unresolved_in_either_replay_view() {
    for hosted in KINDS {
        for shape in ["missing", "diagnostic", "excluded"] {
            let mut state = SessionState::new();
            respond(
                &mut state,
                "call",
                [call(hosted, "pending", "shared", 8_000)],
            );
            let mut result = result(hosted, "result", "shared");
            match shape {
                "diagnostic" => {
                    respond(&mut state, "failed", [result]);
                    let mut entry = state.entries().last().unwrap().json().clone();
                    entry.insert("$type".to_owned(), "errorResponse".into());
                    let mut failed = SessionState::new();
                    failed
                        .push(state.entries().next().unwrap().json().clone())
                        .unwrap();
                    failed.push(entry).unwrap();
                    state = failed;
                }
                "excluded" => {
                    hide([&mut result]);
                    respond(&mut state, "result", [result]);
                }
                _ => {}
            }
            request(&mut state, "current");
            stays(&mut state, false);
        }
    }
}

#[test]
fn test_latest_result_protects_cross_message_declaration() {
    for hosted in KINDS {
        let mut state = SessionState::new();
        respond(&mut state, "call", [call(hosted, "call", "shared", 8_000)]);
        request(&mut state, "gap");
        respond(&mut state, "current", [result(hosted, "result", "shared")]);
        stays(&mut state, false);
    }
}

#[test]
fn test_hosted_mcp_atomicity_at_real_openai_replay_leaf() {
    for is_eager in KINDS {
        for (can_go, results) in [(false, 1), (false, 2), (true, 1), (true, 2)] {
            pair_with_gaps((true, is_eager), "assistant", true, results, can_go);
        }
    }
}

#[test]
fn test_sequential_hosted_mcp_reuse_keeps_outputs_with_their_own_declaration() {
    for is_eager in KINDS {
        let mut old = [
            call(true, "old-call", "shared", 8_000),
            result(true, "first-result", "shared"),
            result(true, "repeated-result", "shared"),
        ];
        if is_eager {
            hide(&mut old);
        }
        let mut state = SessionState::new();
        respond(&mut state, "old", old);
        request(&mut state, "gap");
        respond(
            &mut state,
            "current",
            [
                call(true, "new-call", "shared", 0),
                result(true, "new-result", "shared"),
            ],
        );
        goes(&mut state, is_eager, 3);
        assert_eq!(ids(&state), ["gap", "new-call", "new-result"]);
    }
}

#[test]
fn test_included_repeated_result_holds_old_completed_occurrence() {
    for hosted in KINDS {
        let mut turn = [
            call(hosted, "call", "shared", 8_000),
            result(hosted, "first", "shared"),
        ];
        hide(&mut turn);
        let mut state = SessionState::new();
        respond(&mut state, "old", turn);
        request(&mut state, "gap");
        respond(
            &mut state,
            "repeated",
            [result(hosted, "repeated", "shared")],
        );
        request(&mut state, "current");
        stays(&mut state, true);
    }
}

#[test]
fn test_sequential_reuse_across_roles_does_not_inflate_the_retained_floor() {
    for (hosted, is_eager) in both() {
        for result_role in ROLES {
            for call_role in ROLES {
                let mut messages = [
                    call(hosted, "A", "shared", 8_000),
                    result(hosted, "B", "shared"),
                    call(hosted, "C", "shared", 0),
                    result(hosted, "D", "shared"),
                ];
                messages[1].role = role(result_role);
                messages[2].role = role(call_role);
                messages[3].role = Role::TOOL;
                if is_eager {
                    hide(&mut messages[..2]);
                }
                let mut state = SessionState::new();
                for message in messages {
                    let turn = message.message_id.clone().unwrap();
                    respond(&mut state, &turn, [message]);
                }
                // An instruction stays always, and results side by side are one group.
                let is_held =
                    result_role == "system" || (result_role == "tool" && call_role == "tool");
                if is_held {
                    stays(&mut state, is_eager);
                } else {
                    goes(&mut state, is_eager, 2);
                    assert_eq!(ids(&state), ["C", "D"], "{result_role} {call_role}");
                }
            }
        }
    }
}

#[test]
fn test_pending_call_in_every_schema_role_survives_at_real_openai_leaf() {
    for (hosted, is_eager) in both() {
        for name in ROLES {
            let mut call = call(hosted, "pending", "shared", 8_000);
            call.role = role(name);
            if is_eager {
                hide([&mut call]);
            }
            let mut state = SessionState::new();
            respond(&mut state, "old", [call]);
            request(&mut state, "current");
            stays(&mut state, is_eager);
            let message = state
                .entries()
                .next()
                .map(|entry: Entry<'_>| entry.messages().unwrap());
            assert_eq!(message.unwrap()[0].role, role(name));
        }
    }
}

#[test]
fn test_tool_pair_in_every_schema_role_is_atomic_at_real_openai_leaf() {
    for (hosted, is_eager) in both() {
        for name in ROLES {
            for is_call in KINDS {
                for (can_go, results) in [(false, 1), (false, 2), (true, 1), (true, 2)] {
                    pair_with_gaps((hosted, is_eager), name, is_call, results, can_go);
                }
            }
        }
    }
}

/// A call, a gap, its result, and maybe another gap and another result. The last turn stays, so `can_go` adds one more.
fn pair_with_gaps(
    (hosted, is_eager): (bool, bool),
    name: &str,
    is_call: bool,
    results: usize,
    can_go: bool,
) {
    let mut call = call(hosted, "call", "shared", 8_000);
    let mut answers: Vec<Message> = ["first", "repeated"][..results]
        .iter()
        .map(|id| result(hosted, id, "shared"))
        .collect();
    if is_call {
        call.role = role(name);
    } else {
        for answer in &mut answers {
            answer.role = role(name);
        }
    }
    if is_eager {
        let hidden = if can_go { results } else { results - 1 };
        hide(answers.iter_mut().take(hidden).chain([&mut call]));
    }
    let mut state = SessionState::new();
    respond(&mut state, "call", [call]);
    for (number, answer) in answers.into_iter().enumerate() {
        request(&mut state, &format!("gap-{number}"));
        respond(&mut state, &format!("answer-{number}"), [answer]);
    }
    if can_go {
        request(&mut state, "current");
    }
    if can_go && name != "system" {
        goes(&mut state, is_eager, 1 + results);
        assert_eq!(ids(&state).len(), results + 1);
    } else {
        stays(&mut state, is_eager);
    }
}
