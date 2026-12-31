//! The address of a conversation.
#![expect(
    clippy::module_inception,
    reason = "the Python class has the name of its file"
)]

mod test_agent_session_compatibility {
    use agent_framework_core::Session;
    use serde_json::{Value, json};

    #[test]
    fn test_agent_session_to_dict() {
        let saved = serde_json::to_value(Session::new()).unwrap();
        assert!(saved["session_id"].is_string());
    }

    #[test]
    fn test_agent_session_from_dict() {
        let session = Session::new();
        let saved: Value = json!(session);
        let restored: Session = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.id(), session.id());
    }
}

mod test_agent_session_id {
    use agent_framework_durable::{AddressVersion, AgentSessionId};

    fn parse(text: &str) -> AgentSessionId {
        AgentSessionId::parse(text, None, None).unwrap()
    }

    fn refused(text: &str) -> String {
        let error = AgentSessionId::parse(text, None, None).unwrap_err();
        error.to_string()
    }

    #[test]
    fn test_init_creates_session_id() {
        let id = AgentSessionId::new("AgentEntity", "test-key-123");
        assert_eq!(
            (id.name.as_str(), id.key.as_str()),
            ("AgentEntity", "test-key-123")
        );
        assert_eq!(id.version, AddressVersion::V1);
    }

    #[test]
    fn test_with_random_key_generates_guid() {
        let id = AgentSessionId::random("AgentEntity");
        assert_eq!(id.name, "AgentEntity");
        assert_eq!(id.key.len(), 32);
        assert!(u128::from_str_radix(&id.key, 16).is_ok());
    }

    #[test]
    fn test_with_random_key_unique_keys() {
        assert_ne!(
            AgentSessionId::random("a").key,
            AgentSessionId::random("a").key
        );
    }

    #[test]
    fn test_str_representation() {
        let id = AgentSessionId::new("AgentEntity", "test-key-123");
        assert_eq!(id.to_string(), "@AgentEntity@test-key-123");
    }

    #[test]
    fn test_repr_representation() {
        let shown = format!("{:?}", AgentSessionId::new("AgentEntity", "test-key"));
        for part in ["AgentSessionId", "AgentEntity", "test-key"] {
            assert!(shown.contains(part), "{shown}");
        }
    }

    #[test]
    fn test_parse_valid_session_id() {
        assert_eq!(
            parse("@AgentEntity@test-key-123"),
            AgentSessionId::new("AgentEntity", "test-key-123")
        );
    }

    #[test]
    fn test_parse_invalid_format_no_prefix() {
        assert!(refused("AgentEntity@test-key").contains("Invalid agent session ID format"));
    }

    #[test]
    fn test_parse_invalid_format_single_part() {
        assert!(refused("@AgentEntity").contains("Invalid agent session ID format"));
    }

    #[test]
    fn test_parse_with_multiple_at_signs_in_key() {
        assert_eq!(
            parse("@AgentEntity@key-with@symbols"),
            AgentSessionId::new("AgentEntity", "key-with@symbols")
        );
    }

    #[test]
    fn test_parse_round_trip() {
        for version in [AddressVersion::V1, AddressVersion::V2] {
            let id = AgentSessionId::new("AgentEntity", "test-key").with_version(version);
            assert_eq!(parse(&id.to_string()), id);
        }
    }

    #[test]
    fn test_to_entity_name_adds_prefix() {
        let name = AgentSessionId::new("TestAgent", "k").entity_name().unwrap();
        assert_eq!(name, "dafx-TestAgent");
    }

    #[test]
    fn test_parse_with_agent_name_override() {
        let id =
            AgentSessionId::parse("@OriginalAgent@test-key-123", Some("OverriddenAgent"), None);
        assert_eq!(
            id.unwrap(),
            AgentSessionId::new("OverriddenAgent", "test-key-123")
        );
    }

    #[test]
    fn test_embedded_historical_logical_name_preserves_its_address() {
        let name = "dafx-v2-assistant";
        for (given, expected, entity) in [
            (None, AddressVersion::V1, "dafx-dafx-v2-assistant"),
            (
                Some(AddressVersion::V1),
                AddressVersion::V1,
                "dafx-dafx-v2-assistant",
            ),
            (
                Some(AddressVersion::V2),
                AddressVersion::V2,
                "dafx-v2-dafx-v2-assistant",
            ),
        ] {
            let id = AgentSessionId::parse("@dafx-v2-assistant@original-key", Some(name), given)
                .unwrap();
            assert_eq!(
                id,
                AgentSessionId::new(name, "original-key").with_version(expected)
            );
            assert_eq!(id.entity_name().unwrap(), entity);
        }
    }

    #[test]
    fn test_parse_without_agent_name_uses_parsed_name() {
        assert_eq!(
            parse("@ParsedAgent@test-key-123"),
            AgentSessionId::new("ParsedAgent", "test-key-123")
        );
    }

    #[test]
    fn test_parse_plain_string_with_agent_name() {
        let id = AgentSessionId::parse("simple-thread-123", Some("TestAgent"), None).unwrap();
        assert_eq!(id, AgentSessionId::new("TestAgent", "simple-thread-123"));
    }

    #[test]
    fn test_parse_plain_string_without_agent_name_raises() {
        assert!(refused("simple-thread-123").contains("Invalid agent session ID format"));
    }
}

mod test_durable_agent_session {
    use agent_framework_core::Session;
    use agent_framework_durable::{AgentSessionId, DurableSession};
    use serde_json::{Value, json};

    fn address() -> AgentSessionId {
        AgentSessionId::new("TestAgent", "test-key")
    }

    fn found(session: &DurableSession) -> Option<AgentSessionId> {
        session.address().unwrap()
    }

    #[test]
    fn test_init_with_durable_session_id() {
        assert_eq!(found(&DurableSession::at(&address())), Some(address()));
    }

    #[test]
    fn test_init_without_durable_session_id() {
        assert_eq!(found(&DurableSession::new()), None);
    }

    #[test]
    fn test_durable_session_id_setter() {
        let session = DurableSession::new();
        session.set_address(&address());
        assert_eq!(found(&session), Some(address()));
    }

    #[test]
    fn test_from_session_id() {
        let address = DurableSession::at(&address()).address().unwrap().unwrap();
        assert_eq!(
            (address.name.as_str(), address.key.as_str()),
            ("TestAgent", "test-key")
        );
    }

    #[test]
    fn test_init_with_service_session_id() {
        let session = DurableSession::at(&address());
        session.session.set_service_id(Some(json!("service-123")));
        assert_eq!(session.session.service_id(), Some(json!("service-123")));
        assert_eq!(found(&session), Some(address()));
    }

    #[test]
    fn test_to_dict_with_durable_session_id() {
        let saved = json!(DurableSession::at(&address()));
        assert_eq!(saved["durable_session_id"], "@TestAgent@test-key");
        assert_eq!(saved["type"], "session");
    }

    #[test]
    fn test_to_dict_without_durable_session_id() {
        assert_eq!(json!(DurableSession::new()).get("durable_session_id"), None);
    }

    fn saved() -> Value {
        json!({
            "type": "session",
            "session_id": "session-123",
            "service_session_id": "service-123",
            "state": {},
            "durable_session_id": "@TestAgent@test-key",
        })
    }

    #[test]
    fn test_from_dict_with_durable_session_id() {
        let session: DurableSession = serde_json::from_value(saved()).unwrap();
        assert_eq!(found(&session), Some(address()));
        assert_eq!(session.session.id(), "session-123");
        assert_eq!(session.session.service_id(), Some(json!("service-123")));
    }

    #[test]
    fn test_from_dict_without_durable_session_id() {
        let mut saved = saved();
        saved.as_object_mut().unwrap().remove("durable_session_id");
        let session: DurableSession = serde_json::from_value(saved).unwrap();
        assert_eq!(found(&session), None);
        assert_eq!(session.session.id(), "session-123");
    }

    #[test]
    fn test_round_trip_serialization() {
        let original = DurableSession::from(Session::with_id("s"));
        original.session.set("kept", json!({"n": 1}));
        original.set_address(&address());
        let restored: DurableSession = serde_json::from_value(json!(original)).unwrap();
        assert_eq!(found(&restored), found(&original));
        assert_eq!(json!(restored), json!(original));
    }

    #[test]
    fn test_from_dict_invalid_durable_session_id_type() {
        let mut saved = saved();
        saved["durable_session_id"] = json!(12345);
        let error = serde_json::from_value::<DurableSession>(saved).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("durable_session_id must be a string"),
            "{error}"
        );
    }
}

mod test_model_integration {
    use agent_framework_durable::{AgentSessionId, DurableSession};
    use serde_json::json;

    #[test]
    fn test_session_id_string_format() {
        let id = AgentSessionId::random("AgentEntity").to_string();
        assert!(id.starts_with("@AgentEntity@"));
    }

    #[test]
    fn test_session_with_durable_id_preserves_on_serialization() {
        let address = AgentSessionId::new("TestAgent", "preserved-key");
        let saved = json!(DurableSession::at(&address));
        let restored: DurableSession = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.address().unwrap(), Some(address));
    }
}
