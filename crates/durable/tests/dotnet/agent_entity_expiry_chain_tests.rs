//! Only one check waits for one entity, and only this one does something.

use serde_json::{Value, json};

use crate::entity::{CHECK, ENTITY, Entity, KEY, add, at, due, imported, old, text, token};

#[tokio::test]
async fn hundred_new_runs_have_exactly_one_pending_signal_async() {
    let mut entity = Entity::new(None);
    for turn in 0..100 {
        entity.run(&format!("request-{turn}"), 20).await;
        assert_eq!(entity.signals.len(), 1);
    }
    assert_eq!(entity.model.calls(), 100);
    assert_eq!(entity.answers().len(), 100);
}

#[tokio::test]
async fn hundred_duplicate_deliveries_schedule_exactly_one_successor_async() {
    let mut entity = Entity::new(None);
    entity.run("request", 2).await;
    let first = entity.signals[0].clone();
    add(entity.state(), "future", false, at(0), Some(at(20)));
    entity.go_to(at(2));
    entity.deliver(&first).await;
    assert_eq!((entity.writes, entity.signals.len()), (2, 2));
    for _ in 1..100 {
        entity.deliver_old(first.input.clone().unwrap()).await;
    }
    assert_eq!(entity.answers(), ["future"]);
}

#[tokio::test]
async fn earlier_deadline_supersedes_once_and_later_runs_reuse_pending_check_async() {
    let mut entity = Entity::new(None);
    entity.run("first", 20).await;
    entity.run("earlier", 5).await;
    assert_eq!(entity.signals.len(), 2);
    let [first, earlier] = [0, 1].map(|number| entity.signals[number].clone());
    assert_eq!(due(&earlier), at(5));
    assert_ne!(token(&first), token(&earlier));
    entity.run("later", 40).await;
    assert_eq!(entity.signals.len(), 2);
    assert_eq!(entity.pending(), earlier.input);
    entity.go_to(at(60));
    entity.deliver_old(first.input.unwrap()).await;

    entity.go_to(at(5));
    entity.deliver(&earlier).await;
    assert_eq!(entity.signals.len(), 3);
    assert_eq!(due(&entity.signals[2]), at(20));
    assert_eq!(entity.answers(), ["first", "later"]);
    entity.go_to(at(60));
    entity.deliver_old(earlier.input.unwrap()).await;
}

#[tokio::test]
async fn later_replacement_keeps_earlier_check_until_it_consumes_and_rotates_async() {
    let mut entity = Entity::new(None);
    entity.run("first", 5).await;
    let first = entity.signals[0].clone();
    // Another program removed the first answer. The clock of this worker can be behind it.
    let data = &mut entity.state()["data"];
    data["terminalResults"] = json!({});
    data["completionReceipts"]["first"]["resultState"] = "unavailable".into();
    data["completionReceipts"]["first"]["resultUnavailableAt"] = text(at(5)).into();
    entity.run("replacement", 20).await;
    assert_eq!(entity.signals.len(), 1);
    assert_eq!(entity.pending(), first.input);

    entity.go_to(at(5));
    entity.deliver(&first).await;
    assert_eq!(entity.signals.len(), 2);
    assert_eq!(due(&entity.signals[1]), at(20));
    assert_ne!(token(&first), token(&entity.signals[1]));
    entity.go_to(at(60));
    entity.deliver_old(first.input.unwrap()).await;
}

#[tokio::test]
async fn overdue_failed_delivery_recovery_replaces_stuck_token_exactly_once_async() {
    for is_new_run in [false, true] {
        let mut entity = Entity::new(None);
        entity.run("first", 2).await;
        entity.run("future", 20).await;
        assert_eq!(entity.signals.len(), 1);
        let first = entity.signals[0].clone();

        // The first check never came.
        entity.go_to(at(3));
        if is_new_run {
            entity.run("new", 30).await;
        } else {
            entity.repair().await;
        }
        assert_eq!(entity.signals.len(), 2);
        assert_ne!(token(&first), token(&entity.signals[1]));
        assert_eq!(entity.receipt("first")["resultState"], "unavailable");
        for _ in 0..100 {
            entity.repair().await;
        }
        assert_eq!(entity.signals.len(), 2);
        entity.go_to(at(60));
        entity.deliver_old(first.input.unwrap()).await;
    }
}

#[tokio::test]
async fn cleared_deleted_non_expiring_and_foreign_generations_never_revive_old_chain_async() {
    let mut entity = Entity::new(None);
    entity.run("first", 2).await;
    let first = entity.signals[0].clone();
    let old = first.input.clone().unwrap();
    entity.go_to(at(2));
    entity.deliver(&first).await;
    assert_eq!(entity.pending(), None);
    assert_eq!(entity.answers(), [""; 0]);
    entity.go_to(at(60));
    entity.deliver_old(old.clone()).await;
    entity.state = None;
    entity.deliver_old(old.clone()).await;
    let mut state = imported(false, at(0));
    add(&mut state, "request", false, at(0), None);
    entity.state = Some(state);
    entity.deliver_old(old.clone()).await;

    entity.state = None;
    entity.go_to(at(0));
    entity.run("first", 2).await;
    assert_eq!(entity.signals.len(), 2);
    assert_ne!(token(&first), token(&entity.signals[1]));
    let own = entity.signals[1].input.clone().unwrap();
    entity.deliver_old(old).await;
    for (name, value) in [
        ("entityId", json!("foreign")),
        ("scheduledTime", json!(text(at(3)))),
        ("token", Value::Null),
    ] {
        let mut other = own.clone();
        other[name] = value;
        entity.deliver_old(other).await;
    }
}

#[tokio::test]
async fn invalid_future_schedule_metadata_blocks_writers_before_model_but_remains_opaque_for_delivery_async()
 {
    let of = |version: Value, entity: &str, at: Value, token: Value| json!({"version": version, "entityId": entity, "scheduledResultExpiryUtc": at, "token": token});
    let mut missing = of(json!(1), ENTITY, Value::Null, Value::Null);
    missing.as_object_mut().unwrap().remove("token");
    let good = "5b9ddf23b2d94e42b1dd4d946134f043";
    let cases = [
        Value::Null,
        json!(false),
        json!([]),
        json!({}),
        of(json!(2), ENTITY, Value::Null, Value::Null),
        of(json!(1), "foreign", Value::Null, Value::Null),
        of(json!(1), ENTITY, json!("bad"), json!("abc")),
        of(json!(1), ENTITY, Value::Null, json!("abc")),
        of(
            json!(1),
            ENTITY,
            json!("2026-09-12T00:00:00Z"),
            json!("0".repeat(32)),
        ),
        of(json!("1"), ENTITY, Value::Null, Value::Null),
        of(json!(1), ENTITY, json!(0), Value::Null),
        missing,
        of(
            json!(1),
            ENTITY,
            json!("2026-09-12T02:00:00+02:00"),
            json!(good),
        ),
    ];
    for case in cases {
        let mut entity = Entity::new(None);
        entity.run("first", 20).await;
        entity.state()["extensionData"] = json!({KEY: case});
        let saved = entity.state.clone();
        let error = entity.try_run("new").await.unwrap_err();
        assert!(error.to_string().contains(KEY), "{case}");
        assert_eq!(entity.model.calls(), 1);
        entity.call(CHECK, None).await.unwrap_err();
        assert_eq!(entity.signals.len(), 1);

        let answer = entity.try_run("first").await.unwrap().unwrap();
        assert!(answer.to_string().contains("response"));
        assert_eq!(entity.model.calls(), 1);
        assert_eq!(entity.state, saved);
    }
}

#[tokio::test]
async fn schedule_metadata_unknown_fields_and_other_extensions_survive_rotation_and_clear_async() {
    let mut entity = Entity::new(None);
    entity.run("first", 20).await;
    let future = json!({"flag": false, "data": null});
    let state = entity.state();
    state["extensionData"][KEY]["future"] = future.clone();
    state["extensionData"]["application"] = json!([0, 1]);
    state["rootFuture"] = false.into();
    let is_kept = |entity: &Entity| {
        let state = entity.state.as_ref().unwrap();
        let extensions = &state["extensionData"];
        assert_eq!(extensions[KEY]["future"], future);
        assert_eq!(extensions["application"], json!([0, 1]));
        assert_eq!(state["rootFuture"], false);
    };
    entity.run("earlier", 5).await;
    assert_eq!(entity.signals.len(), 2);
    is_kept(&entity);
    entity.go_to(at(60));
    entity.deliver(&entity.signals[1].clone()).await;
    assert_eq!(entity.pending(), None);
    is_kept(&entity);
}

#[tokio::test]
async fn failed_cleanup_retains_token_and_retry_consumes_it_exactly_once_async() {
    let mut entity = Entity::new(None);
    entity.run("first", 2).await;
    entity.run("future", 20).await;
    let first = entity.signals[0].clone();
    let saved = entity.state.clone();
    let receipts = &mut entity.state()["data"]["completionReceipts"];
    receipts.as_object_mut().unwrap().remove("first");
    let broken = entity.state.clone();
    entity.go_to(at(3));
    entity.call(CHECK, first.input.clone()).await.unwrap_err();
    assert_eq!(entity.state, broken);
    assert_eq!(entity.signals.len(), 1);

    entity.state = saved;
    entity.deliver(&first).await;
    assert_eq!(entity.signals.len(), 2);
    assert_eq!(entity.pending(), entity.signals[1].input);
    assert_eq!(entity.answers(), ["future"]);
    entity.deliver_old(first.input.unwrap()).await;
}

/// A check of a conversation that somebody deleted, with and without a token.
async fn old_checks() -> [Value; 2] {
    let mut entity = Entity::new(None);
    entity.run("old-generation", 2).await;
    let full = entity.signals[0].input.clone().unwrap();
    [json!({"scheduledTime": full["scheduledTime"]}), full]
}

#[tokio::test]
async fn legacy_stale_checks_have_zero_setters_and_signals_before_and_after_reload_async() {
    for check in old_checks().await {
        for version in ["1.0.0", "1.1.0", "1.2.0"] {
            let mut state = old(version);
            // An old state keeps this value, and nobody reads it.
            state["extensionData"] = json!({KEY: false});
            let mut entity = Entity::new(Some(state));
            entity.go_to(at(60));
            entity.deliver_old(check.clone()).await;
            entity.deliver_old(check.clone()).await;
        }
    }
}

#[tokio::test]
async fn deleted_and_recreated_default_off_legacy_entity_rejects_old_generation_async() {
    for check in old_checks().await {
        let mut entity = Entity::new(None);
        entity.deliver_old(check.clone()).await;
        entity.agent = entity.agent.clone().with_result_cleanup(false);
        entity.run("new-generation", 2).await;
        assert_eq!(entity.state().get("extensionData"), None);
        entity.go_to(at(60));
        entity.deliver_old(check).await;
    }
}

#[tokio::test]
async fn input_bearing_null_is_not_explicit_recovery_async() {
    let mut new = Entity::new(None);
    new.run("expired", 2).await;
    let olds = ["1.0.0", "1.1.0", "1.2.0"].map(|version| Some(old(version)));
    for state in olds.into_iter().chain([new.state, None]) {
        let mut entity = Entity::new(state);
        entity.go_to(at(60));
        entity.deliver_old(Value::Null).await;
    }
}

#[tokio::test]
async fn input_bearing_checks_do_not_hide_mixed_or_unsupported_state_async() {
    for version in [
        "1.0.0", "1.1.0", "1.2.0", "0.0.0", "1.3.0", "3.0.0", "invalid",
    ] {
        let mut state = old(version);
        state["data"]["terminalResults"] = json!({});
        let mut entity = Entity::new(Some(state));
        let check = json!({"scheduledTime": text(at(0))});
        let result = entity.call(CHECK, Some(check)).await;
        assert!(result.is_err(), "{version}");
        assert_eq!((entity.writes, entity.signals.len()), (0, 0));
    }
}

#[tokio::test]
async fn imported_offset_deadlines_persist_utc_schedule_and_survive_reload_async() {
    for (end, zone) in [
        ("22:20:00", "-02:00"),
        ("00:20:00", "+00:00"),
        ("02:20:00", "+02:00"),
    ] {
        let day = if zone == "-02:00" { 11 } else { 12 };
        let mut state = imported(false, at(20));
        for part in ["terminalResults", "completionReceipts"] {
            let end = format!("2026-09-{day}T{end}{zone}");
            state["data"][part]["request"]["resultExpiresAt"] = end.into();
        }
        let mut entity = Entity::new(Some(state));
        entity.repair().await;
        assert_eq!(entity.signals.len(), 1);
        assert_eq!(due(&entity.signals[0]), at(20));
        let pending = entity.pending();
        assert_eq!(pending, entity.signals[0].input);
        assert_eq!(pending.as_ref().unwrap()["scheduledTime"], text(at(20)));
        entity.run("next", 40).await;
        assert_eq!(entity.signals.len(), 1);
        assert_eq!(entity.pending(), pending);
    }
}
