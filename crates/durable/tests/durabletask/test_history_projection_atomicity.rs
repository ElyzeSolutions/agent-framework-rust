//! A message that cannot be read, behind messages that need a name.

use agent_framework_durable::SessionState;
use agent_framework_durable::history::{load, save};
use serde_json::{Value, json};

use crate::history::{end, loaded_texts, names, summary, work};
use crate::state::{empty, map};

fn state(public: Option<&str>, prefix: &str, fields: Option<Value>) -> SessionState {
    let profile = "agent-framework-python.core-fields";
    let mut core = json!({"profile": profile, "version": 1});
    if let Some(fields) = fields {
        core["fields"] = fields;
    }
    let mut messages = json!([
        {"role": "user", "messageId": "duplicate", "contents": [{"$type": prefix, "text": "existing identity"}]},
        {"role": "user", "contents": [{"$type": prefix, "text": "valid earlier message needing repair"}]},
        {"role": "user", "contents": [{"$type": "text", "text": "later message", "pythonCoreFields": core}]},
    ]);
    for number in [1, 2] {
        if let Some(public) = public {
            messages[number]["messageId"] = public.into();
        }
    }
    let mut raw = empty("2.0.0");
    raw["data"]["conversationHistory"] =
        json!([{"$type": "request", "correlationId": "seed", "messages": messages}]);
    SessionState::from_json(map(raw)).unwrap()
}

const PUBLIC: [Option<&str>; 2] = [None, Some("duplicate")];

#[test]
fn test_later_core_projection_failure_preserves_entire_state_and_history_references() {
    for public in PUBLIC {
        let mut state = state(public, "text", None);
        let before = state.clone();
        let error = load(&state).unwrap_err();
        assert!(error.message().contains("core-fields profile"), "{error}");
        let pending = [summary("pending summary", "summary", &[], false)];
        save(&mut state, &pending, end(None)).unwrap_err();
        assert_eq!(state, before);
    }
}

#[test]
fn test_valid_core_profile_allows_identity_repair_and_idempotent_flush() {
    for public in PUBLIC {
        let mut state = state(public, "text", Some(json!({})));
        work(&mut state, |messages| {
            let mark = &mut messages[1].additional_properties;
            mark.insert("mark".to_owned(), true.into());
        });
        let texts = [
            "existing identity",
            "valid earlier message needing repair",
            "later message",
        ];
        assert_eq!(loaded_texts(&state), texts);
        let names = names(&state);
        assert_eq!(names[0], "duplicate");
        assert!(names[1] != "duplicate" && !names[1].is_empty());
    }
}
