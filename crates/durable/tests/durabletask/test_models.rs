mod test_run_request {
    use agent_framework_core::ResponseFormat;
    use agent_framework_core::types::Role;
    use agent_framework_durable::DurableRunRequest;
    use serde_json::{Value, json};

    fn request(id: &str) -> DurableRunRequest {
        DurableRunRequest::new("Hello", id).unwrap()
    }

    fn read(value: Value) -> DurableRunRequest {
        DurableRunRequest::from_json(value).unwrap()
    }

    fn round_trip(request: &DurableRunRequest) -> DurableRunRequest {
        read(request.to_json().unwrap())
    }

    fn structured() -> ResponseFormat {
        ResponseFormat::schema(
            "ModuleStructuredResponse",
            json!({"type": "object", "properties": {"value": {"type": "integer"}}, "required": ["value"]}),
        )
    }

    #[test]
    fn test_init_with_defaults() {
        let request = request("corr-001");
        assert_eq!(
            (request.message.as_str(), request.correlation_id.as_str()),
            ("Hello", "corr-001")
        );
        assert_eq!((request.role, request.response_format), (Role::USER, None));
        assert!(request.enable_tool_calls && request.wait_for_response);
    }

    #[test]
    fn test_init_with_all_fields() {
        let request = all();
        assert_eq!(
            (&request.role, request.response_format.as_ref()),
            (&Role::SYSTEM, Some(&structured()))
        );
        assert!(!request.enable_tool_calls && !request.wait_for_response);
    }

    fn all() -> DurableRunRequest {
        DurableRunRequest {
            response_format: Some(structured()),
            enable_tool_calls: false,
            wait_for_response: false,
            ..request("corr-002").with_role("system")
        }
    }

    #[test]
    fn test_init_coerces_string_role() {
        assert_eq!(request("corr-003").with_role(" System ").role, Role::SYSTEM);
        assert_eq!(request("corr-003").with_role("  ").role, Role::USER);
    }

    #[test]
    fn test_to_dict_with_defaults() {
        assert_eq!(
            request("corr-004").to_json().unwrap(),
            json!({
                "message": "Hello", "enable_tool_calls": true, "wait_for_response": true, "role": "user",
                "request_response_format": "text", "correlationId": "corr-004", "options": {},
            })
        );
    }

    #[test]
    fn test_to_dict_with_all_fields() {
        let saved = all().to_json().unwrap();
        assert_eq!(saved["role"], "system");
        assert_eq!(
            saved["response_format"]["__response_schema_type__"],
            "json_schema"
        );
        assert_eq!(saved["response_format"]["name"], "ModuleStructuredResponse");
        assert_eq!(
            (&saved["enable_tool_calls"], &saved["wait_for_response"]),
            (&json!(false), &json!(false))
        );
        assert_eq!(saved.get("thread_id"), None);
    }

    #[test]
    fn test_from_dict_with_defaults() {
        let read = read(json!({"message": "Hello", "correlationId": "corr-006"}));
        assert_eq!(read, request("corr-006"));
    }

    #[test]
    fn test_from_dict_ignores_thread_id_field() {
        let read =
            read(json!({"message": "Hello", "correlationId": "corr-007", "thread_id": "ignored"}));
        assert_eq!(read, request("corr-007"));
    }

    #[test]
    fn test_from_dict_with_all_fields() {
        let format = all().to_json().unwrap()["response_format"].clone();
        let read = read(json!({
            "message": "Test", "correlationId": "corr-008", "role": "system", "response_format": format,
            "enable_tool_calls": false,
        }));
        assert_eq!((read.message.as_str(), &read.role), ("Test", &Role::SYSTEM));
        assert_eq!(read.response_format, Some(structured()));
        assert!(!read.enable_tool_calls);
    }

    #[test]
    fn test_from_dict_unknown_role_preserves_value() {
        let read =
            read(json!({"message": "Test", "correlationId": "corr-009", "role": "reviewer"}));
        assert_eq!(read.role, "reviewer");
    }

    #[test]
    fn test_from_dict_empty_message() {
        let read = read(json!({"correlationId": "corr-010"}));
        assert_eq!((read.message.as_str(), &read.role), ("", &Role::USER));
    }

    #[test]
    fn test_from_dict_missing_correlation_id_raises() {
        let error = DurableRunRequest::from_json(json!({"message": "Test"})).unwrap_err();
        assert!(error.to_string().contains("correlationId is required"));
    }

    #[test]
    fn test_round_trip_dict_conversion() {
        assert_eq!(round_trip(&all()), all());
    }

    #[test]
    fn test_round_trip_with_pydantic_response_format() {
        for format in [
            structured(),
            ResponseFormat::Text,
            ResponseFormat::JsonObject,
            ResponseFormat::Other(json!({"type": "grammar"}).as_object().unwrap().clone()),
        ] {
            let request = DurableRunRequest {
                response_format: Some(format),
                ..request("corr-012")
            };
            assert_eq!(round_trip(&request), request);
        }
    }

    #[test]
    fn test_round_trip_with_options() {
        let options = json!({"custom": "value", "nested": {"n": [1, null]}});
        let request = DurableRunRequest {
            options: options.as_object().unwrap().clone(),
            ..all()
        };
        assert_eq!(round_trip(&request), request);
    }

    #[test]
    fn test_init_with_correlation_id() {
        assert_eq!(request("corr-123").correlation_id, "corr-123");
    }

    #[test]
    fn test_to_dict_with_correlation_id() {
        assert_eq!(
            request("corr-456").to_json().unwrap()["correlationId"],
            "corr-456"
        );
    }

    #[test]
    fn test_from_dict_with_correlation_id() {
        assert_eq!(
            read(json!({"message": "Test", "correlationId": "corr-789"})).correlation_id,
            "corr-789"
        );
    }

    #[test]
    fn test_round_trip_with_correlation_id() {
        let request = request("corr-124").with_role("system");
        assert_eq!(round_trip(&request), request);
    }

    fn orchestrated(id: &str) -> DurableRunRequest {
        DurableRunRequest {
            orchestration_id: Some(id.to_owned()),
            ..request("corr-125")
        }
    }

    #[test]
    fn test_init_with_orchestration_id() {
        assert_eq!(
            orchestrated("orch-123").orchestration_id.as_deref(),
            Some("orch-123")
        );
    }

    #[test]
    fn test_to_dict_with_orchestration_id() {
        assert_eq!(
            orchestrated("orch-456").to_json().unwrap()["orchestrationId"],
            "orch-456"
        );
    }

    #[test]
    fn test_to_dict_excludes_orchestration_id_when_none() {
        assert_eq!(
            request("corr-127")
                .to_json()
                .unwrap()
                .get("orchestrationId"),
            None
        );
    }

    #[test]
    fn test_from_dict_with_orchestration_id() {
        let read = read(
            json!({"message": "Test", "correlationId": "corr-128", "orchestrationId": "orch-789"}),
        );
        assert_eq!(read.orchestration_id.as_deref(), Some("orch-789"));
    }

    #[test]
    fn test_round_trip_with_orchestration_id() {
        let request = orchestrated("orch-123").with_role("system");
        assert_eq!(round_trip(&request), request);
    }
}
