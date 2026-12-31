//! The session remembers who said yes or no.

use std::collections::BTreeMap;

use agent_framework_core::Session;
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_foundry_hosting_responses::testkit::Decided;
use serde_json::{Value, json};

use super::batches::paths;
use super::change;
use crate::support::approvals::{Guarded, decide, question_with};
use crate::support::models::kept;
use crate::support::sessions::Sessions;
use crate::support::{Caller, ask_in, content};

pub(super) const RECORDS: &str = "_foundry_approval_decisions";
/// How many decisions a session keeps.
pub(super) const MOST: usize = 100;

fn records(sessions: &Sessions, id: &str) -> Vec<Value> {
    let records = sessions.state(id, RECORDS).unwrap();
    records.as_array().unwrap().clone()
}

#[tokio::test]
async fn test_consumed_approvals_leave_private_decision_record() {
    // SHA-256 of {"path":"/safe"} and {"path":"/other"}.
    let hashes = [
        "be9804cc7e27409a8ea4cbec44ee53c0ea263162b4049fca393a412f3f441722",
        "c32bac4d516f8082e326f29b4a850f4828b4083637f276beda8159c69f45a1e3",
    ];
    for is_stream in [false, true] {
        let guarded = Guarded::new(&["/safe", "/other"]);
        let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
        let caller = Caller::local(host).as_user("approver-1");
        let first = caller.say("Hello", false).await;
        assert_eq!(paths(&first), ["/safe", "/other"]);
        let ids = first.questions();
        let mut no = decide(&ids[1], false);
        no["reason"] = json!("not allowed");
        let both = vec![decide(&ids[0], true), no];
        let done = caller.reply_to(&first, both, is_stream).await;
        done.complete();
        guarded.assert_ran(&["/safe"], 2);
        assert!(!done.body.contains(RECORDS));
        // A named user has sessions of its own, so the name has more than the id.
        let name = sessions
            .names()
            .into_iter()
            .find(|it| it.ends_with(&done.id()));
        let by_id: BTreeMap<String, Value> = records(&sessions, &name.unwrap())
            .into_iter()
            .map(|it| (it["approval_request_id"].as_str().unwrap().to_owned(), it))
            .collect();
        assert_eq!(by_id.len(), 2);
        let calls = ["provider-call", "provider-call-1"];
        for (index, id) in ids.iter().enumerate() {
            let record = &by_id[id];
            assert_eq!(record["approved"], index == 0);
            let reason = (index == 1).then_some("not allowed");
            assert_eq!(record.get("reason").and_then(Value::as_str), reason);
            assert_eq!(record["call_id"], calls[index]);
            assert_eq!(record["name"], "delete_file");
            assert_eq!(record["arguments_sha256"], hashes[index]);
            assert_eq!(record["approver_user_id"], "approver-1");
            assert_eq!(record["response_id"], done.id());
            assert!(record["decided_at"].as_str().unwrap().ends_with(['Z', '0']));
        }
    }
}

#[tokio::test]
async fn test_decision_record_is_bounded() {
    let guarded = Guarded::new(&["/safe"]);
    let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("Hello", false).await;
    let old = |index| json!({"request_id": format!("old-{index}")});
    change(&sessions, &first.id(), |session| {
        session.set(RECORDS, json!((0..150).map(old).collect::<Vec<_>>()));
    });
    let id = first.question();
    let done = caller
        .reply_to(&first, vec![decide(&id, true)], false)
        .await;
    done.complete();
    let records = records(&sessions, &done.id());
    assert_eq!(records.len(), MOST);
    assert_eq!(records[0]["request_id"], "old-51");
    assert_eq!(records[MOST - 1]["approval_request_id"], id);
}

/// A question of the agent, with the mark of the host for this occurrence.
fn issued(session: &Session, occurrence: &str) {
    let mut question = json!(question_with("reused-native-id", "call_1", &json!("{}")));
    question["additional_properties"] = json!({"_foundry_approval_occurrence": occurrence});
    ask_in(session, &[content(question)]);
}

#[test]
fn test_approval_decision_survives_snapshot_and_request_id_reuse() {
    let answer = "response-with-staged-decision";
    let session = Session::new();
    issued(&session, "first-occurrence");
    let decided = Decided {
        response_id: answer,
        user: Some("approver-1"),
    };
    let ids = [("mcpr_caller_facing_id", "reused-native-id")];
    decided.stage(&session, &ids, true).unwrap();

    let restored: Session = serde_json::from_value(json!(session)).unwrap();
    issued(&restored, "second-occurrence");
    decided.record(&restored).unwrap();
    decided.record(&restored).unwrap();
    let records: Value = restored.get(RECORDS).unwrap().unwrap();
    assert_eq!(records.as_array().unwrap().len(), 1);
    let record = &records[0];
    assert_eq!(record["request_id"], "reused-native-id");
    assert_eq!(record["occurrence_id"], "first-occurrence");
    assert_eq!(record["approval_request_id"], "mcpr_caller_facing_id");
    assert_eq!(record["approver_user_id"], "approver-1");
    assert_eq!(record["response_id"], answer);
}
