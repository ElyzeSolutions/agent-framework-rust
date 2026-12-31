mod test_is_blank {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_is_blank_none() {
        assert_eq!(value("IsBlank(x)", json!({"x": null})), true);
    }

    #[test]
    fn test_is_blank_empty_string() {
        assert_eq!(value("IsBlank(x)", json!({"x": ""})), true);
    }

    #[test]
    fn test_is_blank_non_empty() {
        for filled in [json!("hello"), json!([1, 2, 3]), json!(0)] {
            assert_eq!(value("IsBlank(x)", json!({"x": filled})), false);
        }
    }
}

mod test_is_blank_edge_cases {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_is_blank_non_empty_dict() {
        let record = json!({"x": {"key": "value"}});
        assert_eq!(value("IsBlank(x)", record), false);
    }
}

mod test_if_func {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_if_true_condition() {
        assert_eq!(value("If(true, \"yes\", \"no\")", json!({})), "yes");
    }

    #[test]
    fn test_if_false_condition() {
        assert_eq!(value("If(false, \"yes\", \"no\")", json!({})), "no");
    }

    #[test]
    fn test_if_no_false_value() {
        assert_eq!(value("If(false, \"yes\")", json!({})), json!(null));
    }
}

mod test_or_func {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_or_all_false() {
        assert_eq!(value("Or(false, false, false)", json!({})), false);
    }

    #[test]
    fn test_or_one_true() {
        assert_eq!(value("Or(false, true, false)", json!({})), true);
    }

    #[test]
    fn test_or_all_true() {
        assert_eq!(value("Or(true, true, true)", json!({})), true);
    }
}

mod test_and_func {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_and_all_true() {
        assert_eq!(value("And(true, true, true)", json!({})), true);
    }

    #[test]
    fn test_and_one_false() {
        assert_eq!(value("And(true, false, true)", json!({})), false);
    }

    #[test]
    fn test_and_all_false() {
        assert_eq!(value("And(false, false, false)", json!({})), false);
    }
}

mod test_not_func {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_not_true() {
        assert_eq!(value("Not(true)", json!({})), false);
    }

    #[test]
    fn test_not_false() {
        assert_eq!(value("Not(false)", json!({})), true);
    }
}

mod test_custom_functions_registry {
    use agent_framework_declarative::{Formula, FormulaErrorKind};

    #[test]
    fn test_all_functions_registered() {
        let names = "MessageText UserMessage AssistantMessage SystemMessage IsBlank CountRows First Last Find Upper Lower Concat Search If Or And Not AgentMessage ForAll";
        for name in names.split(' ') {
            let is_known = ["a", "a, b", "a, b, c"]
                .into_iter()
                .any(|arguments| Formula::parse(&format!("{name}({arguments})")).is_ok());
            assert!(is_known, "{name}");
        }
        let unknown = Formula::parse("Launch(a)").unwrap_err();
        assert_eq!(unknown.kind(), FormulaErrorKind::Function);
    }
}
