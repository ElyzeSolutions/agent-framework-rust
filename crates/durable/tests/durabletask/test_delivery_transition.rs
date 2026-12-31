//! What a write must not change.

use agent_framework_durable::SessionState;
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::state::{at, read, refused};

const DEADLINE: &str = "2026-09-17T12:00:00.123456Z";
const LATE: &str = "2026-09-17T12:00:00.123456000000000000000000000001Z";

fn now() -> DateTime<Utc> {
    at(DEADLINE)
}

fn root() -> Value {
    json!({
        "schemaVersion": "2.0.0",
        "extensionData": {"root": [false, 0, 0.0]},
        "unknownRoot": {"$runtimeType": "inert.Root", "keep": [null, [], {}]},
        "data": {
            "conversationHistory": [
                {"$type": "request", "correlationId": "c", "messages": [{"role": "user"}]},
                {"$type": "response", "correlationId": "c", "messages": [], "unknownHistory": false},
            ],
            "session": {"state": {"opaque": [false, 0]}},
            "historyBinding": {"version": 999, "profile": "inert", "opaque": null},
            "ingestedPositions": {"producer": 3},
            "expirationTimeUtc": null,
            "extensionData": {"data": [null]},
            "unknownData": {"keep": [false, 0]},
            "terminalResults": {"c": {
                "correlationId": "c",
                "outcome": "failed",
                "completedAt": "2026-09-17T10:00:00.000000000000000000000001Z",
                "resultExpiresAt": DEADLINE,
                "unknownResult": {"flag": false, "zero": 0, "items": [false, 0]},
                "extensionData": {"mailbox": [null, false]},
                "error": {
                    "code": "provider_failure",
                    "message": "Original failure.",
                    "details": {"flag": false, "items": [null, 0]},
                    "unknownError": [null, false],
                },
                "response": {
                    "messages": [{
                        "role": "assistant",
                        "messageId": "message-c",
                        "extensionData": {"message": {"flag": false}},
                        "unknownMessage": [false, 0],
                        "contents": [{"$type": "text", "text": "partial answer", "unknownContent": {"flag": false}}],
                    }],
                    "value": false,
                    "responseId": "response-c",
                    "createdAt": "2026-09-17T09:59:59.123456789Z",
                    "usage": {"inputTokenCount": 1, "extensionData": {"provider": [false, 0]}},
                    "extensionData": {"provider": {"flag": false}},
                    "unknownResponse": {"flag": false},
                },
            }},
            "completionReceipts": {
                "c": {
                    "correlationId": "c",
                    "outcome": "failed",
                    "completedAt": "2026-09-17T10:00:00.000000000000000000000001Z",
                    "resultExpiresAt": DEADLINE,
                    "resultState": "available",
                    "unknownReceipt": {"flag": false, "items": [false, 0]},
                    "extensionData": {"receipt": [null, false]},
                },
                "gone": {
                    "correlationId": "gone",
                    "outcome": "succeeded",
                    "completedAt": "2026-09-17T08:00:00+00:00",
                    "resultState": "unavailable",
                    "resultUnavailableAt": "2026-09-17T09:00:00.123456789+00:00",
                    "unknownReceipt": {"flag": false},
                },
            },
        },
    })
}

fn result(raw: &mut Value) -> &mut Value {
    &mut raw["data"]["terminalResults"]["c"]
}

fn receipt(raw: &mut Value) -> &mut Value {
    &mut raw["data"]["completionReceipts"]["c"]
}

fn remove(value: &mut Value, key: &str) {
    value.as_object_mut().unwrap().remove(key).unwrap();
}

fn expire(raw: &Value, gone: &str) -> Value {
    let mut new = raw.clone();
    remove(&mut new["data"]["terminalResults"], "c");
    receipt(&mut new)["resultState"] = json!("unavailable");
    receipt(&mut new)["resultUnavailableAt"] = json!(gone);
    new
}

/// Both states must be valid, or the test would show nothing.
fn check(old: &Value, new: &Value, now: DateTime<Utc>) -> Result<(), String> {
    let (old, new) = (read(old), read(new));
    new.check_follows(&old, now)
        .map_err(|error| error.to_string())
}

fn rejected(old: &Value, new: &Value) {
    check(old, new, now()).unwrap_err();
}

#[test]
fn test_unchanged_complete_snapshot_is_valid_and_observational() {
    let state = read(&root());
    state.check_follows(&state, now()).unwrap();
    assert_eq!(Value::from(state.json().clone()), root());
}

#[test]
fn test_every_part_of_an_existing_terminal_result_is_immutable() {
    let changes = [
        ("/response/value", json!(0)),
        ("/response/value", json!(null)),
        ("/unknownResult/zero", json!(0.5)),
        ("/unknownResult/items", json!([0, false])),
        ("/unknownResult", json!(null)),
        ("/extensionData/mailbox", json!([])),
        ("/error/code", json!("changed_failure")),
        ("/error/message", json!("Changed failure.")),
        ("/error/details/flag", json!(0)),
        ("/error/unknownError", json!([null, 0])),
        ("/response/responseId", json!("different")),
        ("/response/unknownResponse/flag", json!(0)),
        ("/response/extensionData/provider/flag", json!(0)),
        ("/response/usage/extensionData/provider", json!([0, 0])),
        ("/response/messages/0/unknownMessage", json!([0, 0])),
        ("/response/messages/0/contents/0/text", json!("replacement")),
        (
            "/response/messages/0/contents/0/unknownContent/flag",
            json!(0),
        ),
    ];
    for (path, value) in changes {
        let mut new = root();
        *result(&mut new).pointer_mut(path).unwrap() = value;
        rejected(&root(), &new);
    }
    let mut new = root();
    remove(&mut result(&mut new)["response"], "value");
    rejected(&root(), &new);
    let mut new = root();
    result(&mut new)["unknownAdded"] = json!(false);
    rejected(&root(), &new);
}

#[test]
fn test_existing_receipt_unknown_json_and_metadata_are_immutable() {
    let changes: [fn(&mut Value); 5] = [
        |receipt| receipt["unknownReceipt"]["flag"] = json!(0),
        |receipt| receipt["unknownReceipt"]["items"] = json!([0, false]),
        |receipt| remove(receipt, "unknownReceipt"),
        |receipt| receipt["unknownAdded"] = json!(null),
        |receipt| receipt["extensionData"]["receipt"] = json!([]),
    ];
    for change in changes {
        let mut new = root();
        change(receipt(&mut new));
        rejected(&root(), &new);
    }
}

#[test]
fn test_rewriting_both_members_of_a_valid_pair_does_not_bypass_immutability() {
    for change in [
        "outcome",
        "completedAt",
        "resultExpiresAt",
        "expiry-added",
        "expiry-removed",
    ] {
        let mut old = root();
        if change == "expiry-added" {
            remove(result(&mut old), "resultExpiresAt");
            remove(receipt(&mut old), "resultExpiresAt");
        }
        let mut new = old.clone();
        for part in [result, receipt] {
            let record = part(&mut new);
            match change {
                "outcome" => record["outcome"] = json!("succeeded"),
                "completedAt" => {
                    record["completedAt"] = json!("2026-09-17T10:00:00.000000000000000000000002Z");
                }
                "expiry-removed" => remove(record, "resultExpiresAt"),
                _ => record["resultExpiresAt"] = json!("2026-09-17T12:01:00Z"),
            }
        }
        if change == "outcome" {
            remove(result(&mut new), "error");
        }
        rejected(&old, &new);
    }
}

#[test]
fn test_expiry_allows_a_complete_available_to_unavailable_transition() {
    let later = at("2026-09-17T12:00:00.123457Z");
    let cases = [
        (DEADLINE, now()),
        ("2026-09-17T17:30:00.123456+05:30", now()),
        (LATE, later),
    ];
    for (gone, clock) in cases {
        check(&root(), &expire(&root(), gone), clock).unwrap();
    }
}

#[test]
fn test_removal_cannot_invent_a_deadline_or_use_a_future_or_premature_clock() {
    let early = now() - TimeDelta::microseconds(1);
    check(&root(), &expire(&root(), DEADLINE), early).unwrap_err();
    rejected(&root(), &expire(&root(), LATE));

    let mut old = root();
    remove(result(&mut old), "resultExpiresAt");
    remove(receipt(&mut old), "resultExpiresAt");
    rejected(&old, &expire(&old, DEADLINE));

    let mut new = expire(&root(), DEADLINE);
    receipt(&mut new)["unknownReceipt"]["flag"] = json!(0);
    rejected(&root(), &new);
}

#[test]
fn test_unavailable_timestamp_must_reach_exact_fractional_deadline_not_rounded_microsecond() {
    let mut old = root();
    result(&mut old)["resultExpiresAt"] = json!(LATE);
    receipt(&mut old)["resultExpiresAt"] = json!(LATE);
    read(&old);
    refused(&expire(&old, DEADLINE));
}

#[test]
fn test_committed_completion_cannot_be_reopened_deleted_or_rewritten() {
    let expired = expire(&root(), DEADLINE);
    let later = now() + TimeDelta::seconds(1);
    let refuse = |old: &Value, change: fn(&mut Value)| {
        let mut new = old.clone();
        change(&mut new);
        check(old, &new, later).unwrap_err();
    };
    refuse(&expired, |new| *new = root());
    refuse(&expired, |new| {
        remove(&mut new["data"]["completionReceipts"], "c");
    });
    refuse(&root(), |new| {
        remove(&mut new["data"]["completionReceipts"], "c");
        remove(&mut new["data"]["terminalResults"], "c");
    });
    refuse(&expired, |new| {
        receipt(new)["resultUnavailableAt"] = json!("2026-09-17T12:00:00.123457Z");
    });
    refuse(&expired, |new| receipt(new)["outcome"] = json!("succeeded"));
}

#[test]
fn test_non_delivery_state_can_change_and_new_pairs_can_be_added_without_rewriting_committed_pairs()
{
    let mut new = root();
    let data = &mut new["data"];
    data["conversationHistory"] = json!([]);
    data["session"] = json!({"state": {"new": [false, 0]}});
    data["ingestedPositions"]["producer"] = json!(4);
    data["historyBinding"] = json!([null, false, {"version": 999}]);
    data["expirationTimeUtc"] = json!("2026-09-18T12:00:00Z");
    data["extensionData"]["data"] = json!(["changed"]);
    let mut record = json!({"correlationId": "new", "outcome": "succeeded", "completedAt": "2026-09-17T12:00:00.123456+00:00"});
    let mut stored = record.clone();
    stored["response"] = json!({"messages": [], "value": null, "unknownResponse": [false, 0]});
    record["resultState"] = json!("available");
    data["terminalResults"]["new"] = stored;
    data["completionReceipts"]["new"] = record;
    new["unknownRoot"]["keep"] = json!(["changed"]);
    check(&root(), &new, now()).unwrap();
}

#[test]
fn test_shared_snapshot_validation_still_requires_an_exact_complete_pair() {
    let changes: [fn(&mut Value); 6] = [
        |raw| remove(&mut raw["data"]["completionReceipts"], "c"),
        |raw| remove(&mut raw["data"]["terminalResults"], "c"),
        |raw| receipt(raw)["correlationId"] = json!("C"),
        |raw| receipt(raw)["outcome"] = json!("succeeded"),
        |raw| receipt(raw)["completedAt"] = json!("2026-09-17T10:00:00.000000000000000000000002Z"),
        |raw| remove(receipt(raw), "resultExpiresAt"),
    ];
    for change in changes {
        let mut raw = root();
        change(&mut raw);
        refused(&raw);
    }
}

#[test]
fn test_pair_matching_compares_instants_without_normalizing_original_strings() {
    let mut raw = root();
    receipt(&mut raw)["completedAt"] = json!("2026-09-17T15:30:00.000000000000000000000001+05:30");
    receipt(&mut raw)["resultExpiresAt"] =
        json!("2026-09-17T05:00:00.123456000000000000000000000000-07:00");
    check(&raw, &raw, now()).unwrap();
    assert_eq!(Value::from(read(&raw).into_json()), raw);
}

#[test]
fn test_transition_validates_later_records_before_accepting_an_earlier_expiry() {
    for mut raw in [root(), expire(&root(), DEADLINE)] {
        raw["data"]["completionReceipts"]["later"] = json!({
            "correlationId": "later", "outcome": "succeeded",
            "completedAt": "2026-09-17T10:00:00Z", "resultState": "available",
        });
        SessionState::from_json(raw.as_object().unwrap().clone()).unwrap_err();
    }
}

#[test]
fn test_exact_committed_identity_and_receipt_json_survive_even_equivalent_snapshot_rewrites() {
    let refuse = |change: fn(&mut Value)| {
        let mut new = root();
        change(&mut new);
        rejected(&root(), &new);
    };
    refuse(|new| {
        for name in ["terminalResults", "completionReceipts"] {
            let part = new["data"][name].as_object_mut().unwrap();
            let mut record = part.remove("c").unwrap();
            record["correlationId"] = json!("C");
            part.insert("C".to_owned(), record);
        }
    });
    refuse(|new| {
        for part in [result, receipt] {
            part(new)["completedAt"] = json!("2026-09-17T15:30:00.000000000000000000000001+05:30");
        }
    });
    refuse(|new| {
        new["data"]["completionReceipts"]["gone"]["resultExpiresAt"] =
            json!("2026-09-17T09:00:00Z");
    });
    refuse(|new| new["data"]["completionReceipts"]["gone"]["unknownReceipt"]["flag"] = json!(0));
}
