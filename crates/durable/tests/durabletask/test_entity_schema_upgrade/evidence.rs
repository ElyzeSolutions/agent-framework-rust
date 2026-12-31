//! A list with old turns, and the start without one.

use super::*;

fn with_proof(client: &FakeClient, proof: &OldProof) -> DurableAgent {
    let proof = proof.clone();
    let agent = chat(client).with_version(AddressVersion::V2);
    agent.with_old_proofs(move |_, _| Ok(proof.clone()))
}

#[tokio::test]
async fn test_invalid_supplied_evidence_rejects_before_request_decode_or_effects() {
    for wrong in [json!(null), json!([]), json!({})] {
        for proof in [
            OldProof {
                turns: Some(wrong.clone()),
                ..OldProof::default()
            },
            OldProof {
                inputs: Some(wrong.clone()),
                ..OldProof::default()
            },
        ] {
            for source in [empty("1.1.0"), old_talk()] {
                let client = model();
                let agent = with_proof(&client, &proof);
                let mut host = host_of(agent, OLD_ADDRESS, Some(&source));
                let error = host.call("run", Some(json!("no request"))).await;
                let error = error.unwrap_err().to_string();
                assert!(error.contains("evidence requires exactly"), "{error}");
                check_untouched(&host, &client, Some(&source));
            }
        }
    }
    // A program that cannot find the proof now must not go on without it.
    let client = model();
    let agent = chat(&client).with_version(AddressVersion::V2);
    let agent = agent.with_old_proofs(|_, _| Err(Error::other("the journal is not there")));
    let source = old_talk();
    let mut host = host_of(agent, OLD_ADDRESS, Some(&source));
    host.call("run", Some(turn())).await.unwrap_err();
    check_untouched(&host, &client, Some(&source));
}

#[tokio::test]
async fn test_omitted_evidence_and_empty_mapping_intentionally_start_cutover() {
    let source = old_talk();
    let client = FakeClient::new(["one", "two"].map(say));
    for agent in [agent(&client), with_proof(&client, &OldProof::default())] {
        let mut host = host_of(agent, OLD_ADDRESS, Some(&source));
        host.call("run", Some(turn())).await.unwrap();
        let data = &host.raw()["data"];
        let receipts = data["completionReceipts"].as_object().unwrap();
        assert_eq!(receipts.keys().collect::<Vec<_>>(), ["turn-1"]);
        assert_eq!(data["terminalResults"].get("old-turn"), None);
    }
    assert_eq!(client.calls(), 2);
}

#[tokio::test]
async fn test_cutover_preserves_valid_session_and_opaque_json_without_recovering_old_completions() {
    let mut source = old_talk();
    source["data"]["session"] = json!({
        "session_id": OLD_ADDRESS,
        "state": {"customer": {"retained": [false, 1, null]}},
        "service_session_id": {"provider": "opaque-continuation"},
    });
    source["extensionData"] = json!({"customer": {"preserved": true}});
    let new = upgraded(&source);
    assert_eq!(new["data"]["session"], source["data"]["session"]);
    assert_eq!(new["data"]["completionReceipts"], json!({}));
    assert_eq!(new["data"]["terminalResults"], json!({}));

    let plain = Plain::say("reply-1").durable();
    let agent = plain.with_version(AddressVersion::V2).with_old_sessions();
    let mut host = host_of(agent, OLD_ADDRESS, Some(&source));
    host.say("hello", "turn-1").await;
    let state = host.raw();
    assert_eq!(state["extensionData"], source["extensionData"]);
    let session = &state["data"]["session"];
    let old = &source["data"]["session"];
    assert_eq!(session["service_session_id"], old["service_session_id"]);
    assert_eq!(session["state"]["customer"], old["state"]["customer"]);
    assert_eq!(state["data"]["completionReceipts"].get("old-turn"), None);
}

#[tokio::test]
async fn test_evidence_backed_legacy_conversion_does_not_invent_completion_time() {
    let source = old_talk();
    let completed = "2024-01-03T04:05:06+00:00";
    let agent = |client: &FakeClient| {
        let agent = chat(client).with_version(AddressVersion::V2);
        agent.with_old_proofs(move |snapshot, address| {
            assert_eq!(address, OLD_ADDRESS);
            let mut result = result("old-turn", "succeeded");
            result["completedAt"] = completed.into();
            Ok(OldProof {
                turns: Some(turns(&json!(snapshot), &[result])),
                ..OldProof::default()
            })
        })
    };
    let mut new = host_of(agent(&model()), OLD_ADDRESS, Some(&source));
    new.say("hello", "turn-1").await;
    let receipts = &new.raw()["data"]["completionReceipts"];
    assert_eq!(receipts["old-turn"]["completedAt"], completed);

    // A late retry of the old turn gets its old answer, and saves the new version of the state.
    let client = model();
    let mut late = host_of(agent(&client), OLD_ADDRESS, Some(&source));
    assert_eq!(
        late.say("hello", "old-turn").await.text(),
        "original result"
    );
    assert_eq!(late.raw()["schemaVersion"], "2.0.0");
    assert_eq!(client.calls(), 0);
}
