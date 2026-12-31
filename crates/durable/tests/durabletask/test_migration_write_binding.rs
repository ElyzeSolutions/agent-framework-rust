//! Port of `test_migration_write_binding.py`: the only way to note a move is the operation for it.

use serde_json::json;

use crate::migration::{SESSION, failed, source};
use crate::moved::{DESTINATION, Program, nothing, order, proven_order};
use crate::service::saved_session;
use crate::state::empty;

#[tokio::test]
async fn test_migrate_can_initialize_a_committed_empty_v2_destination() {
    let mut program = Program::local(None);
    program.host.reset().await;
    assert_eq!(program.host.raw(), empty("2.0.0"));
    let order = order(&nothing());
    program.take(&order).await;
    assert_eq!(saved_session(&program.host)["session_id"], SESSION);
    assert_eq!(
        program.data()["migration"]["destinationSessionId"],
        DESTINATION
    );
    assert_eq!(program.host.writes, 2);
    program.take_again(&order).await;
    program.check_idle();
}

/// A field that an operator added, and the ones of the program, stay with the notes of the move.
#[tokio::test]
async fn test_normal_edits_retry_reset_and_expiry_preserve_binding() {
    let order = proven_order(&source(), &[failed("done")]);
    let mut program = Program::local(None);
    program.take(&order).await;
    let mut state = program.host.raw();
    let values = json!({"values": [false, 0, 0.0]});
    state["applicationRoot"] = values.clone();
    state["data"]["applicationMetadata"] = values.clone();
    state["data"]["migration"]["operatorNotes"] = values;
    state["data"]["session"]["state"]["application"] = json!({"edited": true});

    let mut program = Program::local(Some(state.clone()));
    program.take_again(&order).await;
    program.host.reset().await;
    let data = state["data"].as_object_mut().unwrap();
    data.remove("session");
    data["conversationHistory"] = json!([]);
    assert_eq!(program.host.raw(), state);
    program.take_again(&order).await;

    // The time of the old answer ends, and its receipt stays.
    for list in ["terminalResults", "completionReceipts"] {
        state["data"][list]["done"]["resultExpiresAt"] = "2024-02-01T00:00:00+00:00".into();
    }
    let mut program = Program::local(Some(state.clone()));
    let expired = program.host.call("expire_responses", None).await.unwrap();
    assert_eq!(expired, Some(json!(1)));
    let data = program.data();
    assert_eq!(data["migration"], state["data"]["migration"]);
    assert_eq!(data["terminalResults"], json!({}));
    assert_eq!(
        data["completionReceipts"]["done"]["resultState"],
        "unavailable"
    );
    assert_eq!(
        program.host.raw()["applicationRoot"],
        state["applicationRoot"]
    );
    program.take_again(&order).await;
    program.check_idle();
}
