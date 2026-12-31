//! A session, and the types in its state.

use agent_framework_core::Session;
use agent_framework_core::types::{ErrorKind, Message};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

fn again(session: &Session) -> Session {
    let text = serde_json::to_string(session).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn read(json: Value) -> Session {
    serde_json::from_value(json).unwrap()
}

mod test_agent_session {
    use super::*;

    fn service_id() -> Value {
        json!({"context_id": "ctx-123", "task_id": "task-456", "task_state": "working"})
    }

    #[test]
    fn test_auto_generates_session_id() {
        assert_ne!(Session::new().id(), "");
        assert_ne!(Session::new().id(), Session::new().id());
    }

    #[test]
    fn test_custom_session_id() {
        assert_eq!(Session::with_id("custom-123").id(), "custom-123");
    }

    #[test]
    fn test_state_starts_empty() {
        assert!(Session::new().state().unwrap().is_empty());
    }

    #[test]
    fn test_service_session_id() {
        let session = Session::new();
        session.set_service_id(Some(json!("svc-456")));
        assert_eq!(session.service_id(), Some(json!("svc-456")));
    }

    #[test]
    fn test_service_session_id_accepts_structured_mapping() {
        let session = Session::new();
        session.set_service_id(Some(service_id()));
        assert_eq!(session.service_id(), Some(service_id()));
    }

    #[test]
    fn test_to_dict() {
        let session = Session::with_id("s1");
        session.set_service_id(Some(json!("svc1")));
        session.set("key", json!("value"));
        let json = serde_json::to_value(&session).unwrap();
        assert_eq!(json["type"], "session");
        assert_eq!(json["session_id"], "s1");
        assert_eq!(json["service_session_id"], "svc1");
        assert_eq!(json["state"], json!({"key": "value"}));
    }

    #[test]
    fn test_from_dict() {
        let session = read(json!({
            "type": "session",
            "session_id": "s1",
            "service_session_id": "svc1",
            "state": {"key": "value"},
        }));
        assert_eq!(session.id(), "s1");
        assert_eq!(session.service_id(), Some(json!("svc1")));
        assert_eq!(json!(session.state().unwrap()), json!({"key": "value"}));
    }

    #[test]
    fn test_roundtrip() {
        let session = Session::with_id("rt-1");
        session.set("messages", json!(["a", "b"]));
        session.set("count", json!(42));
        let again = again(&session);
        assert_eq!(again.id(), "rt-1");
        let expected = json!({"messages": ["a", "b"], "count": 42});
        assert_eq!(json!(again.state().unwrap()), expected);
    }

    #[test]
    fn test_roundtrip_with_structured_service_session_id() {
        let session = Session::with_id("rt-2");
        session.set_service_id(Some(service_id()));
        let again = again(&session);
        assert_eq!(again.id(), "rt-2");
        assert_eq!(again.service_id(), Some(service_id()));
    }

    #[test]
    fn test_from_dict_missing_state() {
        let session = read(json!({"session_id": "s1"}));
        assert_eq!(session.id(), "s1");
        assert!(session.state().unwrap().is_empty());
    }
}

/// Python registers a type and finds it by the tag in the JSON. In Rust the reader names the type.
mod test_state_type_registry {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Plain {
        value: String,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename = "type_constant_state_test")]
    struct Tagged {
        value: String,
    }

    #[test]
    fn test_same_registration_is_idempotent() {
        let session = Session::new();
        let value = Plain {
            value: "ok".to_owned(),
        };
        session.set("value", value.clone());
        for _ in 0..2 {
            assert_eq!(session.get("value").unwrap(), Some(value.clone()));
        }
    }

    #[test]
    fn test_type_constant_is_used_as_default_identifier() {
        let session = Session::with_id("type-constant");
        let value = Tagged {
            value: "ok".to_owned(),
        };
        session.set("value", value.clone());
        let state = session.state().unwrap();
        assert_eq!(state["value"]["type"], "type_constant_state_test");
        assert_eq!(again(&session).get("value").unwrap(), Some(value));
    }

    #[test]
    fn test_custom_encoder_and_decoder_support_plain_classes() {
        /// The JSON has another form than the type.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(from = "Plain", into = "Plain")]
        struct Callback(String);
        impl From<Plain> for Callback {
            fn from(plain: Plain) -> Self {
                Self(plain.value)
            }
        }
        impl From<Callback> for Plain {
            fn from(callback: Callback) -> Self {
                Self { value: callback.0 }
            }
        }
        let session = Session::with_id("callback");
        session.set("value", Callback("ok".to_owned()));
        assert_eq!(session.state().unwrap()["value"], json!({"value": "ok"}));
        let value = again(&session).get("value").unwrap();
        assert_eq!(value, Some(Callback("ok".to_owned())));
    }

    #[test]
    fn test_conflicting_type_identifier_is_rejected() {
        #[derive(Debug, Clone, Default, Serialize, Deserialize)]
        struct Other {
            count: u32,
        }
        let session = Session::new();
        let value = Plain {
            value: "ok".to_owned(),
        };
        session.set("value", value.clone());
        let error = session.get::<Other>("value").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);
        let error = session.update("value", |other: &mut Other| other.count += 1);
        assert_eq!(error.unwrap_err().kind(), ErrorKind::Storage);
        assert_eq!(session.get("value").unwrap(), Some(value));
    }

    #[test]
    fn test_unknown_type_tag_remains_a_raw_dict() {
        let value = json!({"type": "future_state_type", "nested": {"count": 1}});
        let session = read(json!({"session_id": "unknown", "state": {"value": value}}));
        assert_eq!(session.get::<Value>("value").unwrap(), Some(value));
    }

    #[test]
    fn test_registered_child_tag_does_not_hijack_message_payload() {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type", rename = "text")]
        struct TextState {
            value: String,
        }
        let session = Session::with_id("message");
        let text = TextState {
            value: "mine".to_owned(),
        };
        session.set("message", Message::user("hello"));
        session.set("text", text.clone());
        let again = again(&session);
        let message: Message = again.get("message").unwrap().unwrap();
        assert_eq!(message.text(), "hello");
        assert_eq!(again.get("text").unwrap(), Some(text));
    }
}
