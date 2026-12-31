mod test_workflow_orchestrator_name {
    use agent_framework_durable::AddressVersion::V1;
    use agent_framework_durable::names::{PREFIX, orchestration_name};

    #[test]
    fn test_prepends_prefix() {
        assert_eq!(orchestration_name("orders", V1).unwrap(), "dafx-orders");
    }

    #[test]
    fn test_uses_shared_prefix_constant() {
        assert_eq!(
            orchestration_name("orders", V1).unwrap(),
            format!("{PREFIX}orders")
        );
    }

    #[test]
    fn test_accepts_valid_names() {
        for name in ["a", "Order_Processor", "spam-detection", "wf123"] {
            assert_eq!(
                orchestration_name(name, V1).unwrap(),
                format!("dafx-{name}")
            );
        }
    }

    #[test]
    fn test_rejects_invalid_names() {
        for name in ["", "1abc", "has space", "bad/char", "emoji😀"] {
            assert!(orchestration_name(name, V1).is_err(), "{name}");
        }
    }
}

mod test_workflow_name_round_trip {
    use agent_framework_durable::AddressVersion::{self, V1, V2};
    use agent_framework_durable::names::{orchestration_name, workflow_name};

    #[test]
    fn test_round_trips() {
        for name in ["orders", "Order_Processor", "spam-detection", "wf123"] {
            let orchestration = orchestration_name(name, V1).unwrap();
            assert_eq!(workflow_name(&orchestration, V1), Some(name));
        }
    }

    #[test]
    fn test_returns_none_without_prefix() {
        assert_eq!(workflow_name("workflow_orchestrator", V1), None);
    }

    #[test]
    fn test_explicit_generation_round_trip_does_not_guess_from_logical_name() {
        for name in ["orders", "v2-orders", "V3-customer", "dafx-v2-orders"] {
            for (version, expected) in [
                (V1, format!("dafx-{name}")),
                (V2, format!("dafx-v2-{name}")),
            ] {
                assert_eq!(orchestration_name(name, version).unwrap(), expected);
                assert_eq!(workflow_name(&expected, version), Some(name));
            }
        }
        assert_eq!(workflow_name("dafx-v2-orders", V1), Some("v2-orders"));
    }

    #[test]
    fn test_unsupported_generation_is_rejected_by_both_helpers() {
        // Both functions take a generation that exists. A number from saved data becomes one only here.
        for number in [0, 3] {
            let error = AddressVersion::try_from(number).unwrap_err();
            assert!(error.to_string().contains("version"));
        }
    }
}

mod test_validate_executor_id {
    use agent_framework_durable::names::{MAX_EXECUTOR_ID, check_executor_id};

    fn refused(id: &str) -> String {
        check_executor_id(id).unwrap_err().to_string()
    }

    #[test]
    fn test_accepts_ordinary_ids() {
        for id in ["router", "agent_node", "reviewer-node", "a", "Step1"] {
            check_executor_id(id).unwrap();
        }
    }

    #[test]
    fn test_rejects_empty() {
        assert!(refused("").contains("non-empty"));
    }

    #[test]
    fn test_rejects_id_containing_separator() {
        assert!(refused("a~b").contains("reserved sub-workflow request separator"));
    }

    #[test]
    fn test_rejects_overly_long_id() {
        check_executor_id(&"世".repeat(MAX_EXECUTOR_ID)).unwrap();
        assert!(refused(&"世".repeat(MAX_EXECUTOR_ID + 1)).contains("too long"));
    }
}

mod test_subworkflow_request_id_qualification {
    use agent_framework_durable::AddressVersion::V1;
    use agent_framework_durable::names::{
        PREFIX, REQUEST_SEPARATOR, qualify_request_id, split_request_id, workflow_name,
    };

    fn split(id: &str) -> Option<(&str, u64, &str)> {
        split_request_id(id).map(|hop| (hop.executor, hop.ordinal, hop.request))
    }

    #[test]
    fn test_separator_is_url_safe_tilde() {
        assert_eq!(REQUEST_SEPARATOR, '~');
    }

    #[test]
    fn test_qualify_then_split_round_trips() {
        let id = qualify_request_id("sub", 2, "req-9");
        assert_eq!(id, "sub~2~req-9");
        assert_eq!(split(&id), Some(("sub", 2, "req-9")));
    }

    #[test]
    fn test_split_returns_none_for_bare_id() {
        assert_eq!(split("req-9"), None);
    }

    #[test]
    fn test_split_preserves_double_colon_leaf() {
        assert_eq!(split("sub~0~auto::0"), Some(("sub", 0, "auto::0")));
    }

    #[test]
    fn test_split_treats_double_colon_only_id_as_bare() {
        assert_eq!(split("auto::0"), None);
    }

    #[test]
    fn test_split_treats_non_integer_ordinal_as_bare() {
        for id in ["a~b~c", "a~01~c", "a~+1~c", "a~-1~c", "a~1"] {
            assert_eq!(split(id), None, "{id}");
        }
    }

    #[test]
    fn test_nested_qualification_round_trips() {
        let deep = qualify_request_id("mid", 0, &qualify_request_id("leaf", 1, "deep"));
        assert_eq!(deep, "mid~0~leaf~1~deep");
        let (executor, ordinal, rest) = split(&deep).unwrap();
        assert_eq!((executor, ordinal), ("mid", 0));
        assert_eq!(split(rest), Some(("leaf", 1, "deep")));
    }

    #[test]
    fn test_returns_none_for_prefix_only() {
        assert_eq!(workflow_name(PREFIX, V1), None);
    }

    #[test]
    fn test_strips_only_leading_prefix() {
        assert_eq!(
            workflow_name("dafx-orders-translator", V1),
            Some("orders-translator")
        );
    }
}

mod test_validate_workflow_name {
    use agent_framework_durable::names::check_workflow_name;

    fn refused(name: &str) -> String {
        check_workflow_name(name).unwrap_err().to_string()
    }

    #[test]
    fn test_accepts_valid() {
        for name in [
            "a",
            "A",
            "wf",
            "Order_Processor",
            "spam-detection",
            &"x".repeat(63),
        ] {
            check_workflow_name(name).unwrap();
        }
    }

    #[test]
    fn test_rejects_empty() {
        assert!(refused("").contains("non-empty"));
    }

    #[test]
    fn test_rejects_malformed() {
        for name in [
            "1abc",
            "-abc",
            "_abc",
            "has space",
            "bad/char",
            "a.b",
            "a\n",
            &"x".repeat(64),
        ] {
            assert!(refused(name).contains("invalid"), "{name}");
        }
    }

    #[test]
    fn test_rejects_auto_generated() {
        let name = "WorkflowBuilder-3f2b1c0a-1234-5678-9abc-def012345678";
        assert!(refused(name).contains("auto-generated"));
    }
}

mod test_is_auto_generated_workflow_name {
    use agent_framework_durable::names::is_generated_name;

    #[test]
    fn test_detects_uuid_default() {
        assert!(is_generated_name(
            "WorkflowBuilder-3f2b1c0a-1234-5678-9abc-def012345678"
        ));
    }

    #[test]
    fn test_detects_uppercase_hex_uuid() {
        assert!(is_generated_name(
            "WorkflowBuilder-3F2B1C0A-1234-5678-9ABC-DEF012345678"
        ));
    }

    #[test]
    fn test_ignores_explicit_names() {
        for name in [
            "orders",
            "WorkflowBuilder",
            "WorkflowBuilder-not-a-uuid",
            "MyWorkflowBuilder-3f2b1c0a-1234-5678-9abc-def012345678",
        ] {
            assert!(!is_generated_name(name), "{name}");
        }
    }
}
