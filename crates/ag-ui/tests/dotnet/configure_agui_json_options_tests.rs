//! `ConfigureAGUIJsonOptionsTests`

use agent_framework_ag_ui::{Event, EventKind};
use serde_json::json;

/// A client takes an optional field that is absent, and refuses one that is `null`.
#[test]
fn add_agui_server_configures_json_options_omits_optional_fields_with_no_value() {
    let event = Event::from(EventKind::RunStarted {
        thread_id: "thread".to_owned(),
        run_id: "run".to_owned(),
        parent_run_id: None,
        input: None,
    });
    let expected = json!({"type": "RUN_STARTED", "threadId": "thread", "runId": "run"});
    assert_eq!(serde_json::to_value(event).unwrap(), expected);
}
