//! The middleware of a program, by kind. The type of a middleware says where it belongs.

mod test_categorize_middleware {
    use agent_framework_core::MiddlewareSet;
    use agent_framework_core::types::ErrorKind;
    use agent_framework_engine::LoopConfig;

    use super::super::{Pass, sizes};

    #[test]
    fn test_categorize_middleware_with_tuple() {
        let set = MiddlewareSet::new()
            .with_chat(Pass)
            .with_tool(Pass)
            .with_agent(Pass);
        assert_eq!(sizes(&set), [1, 1, 1]);
    }

    #[test]
    fn test_categorize_middleware_with_list() {
        let mut set = MiddlewareSet::new();
        set.extend(MiddlewareSet::new().with_chat(Pass).with_tool(Pass));
        assert_eq!(sizes(&set), [0, 1, 1]);
    }

    #[test]
    fn test_categorize_middleware_with_none() {
        assert_eq!(sizes(&MiddlewareSet::default()), [0, 0, 0]);
    }

    #[test]
    fn test_categorize_middleware_with_single_item() {
        assert_eq!(sizes(&MiddlewareSet::new().with_chat(Pass)), [0, 1, 0]);
    }

    #[test]
    fn test_categorize_middleware_supported_categories_raises_for_bundle_members() {
        let check = |middleware| {
            let config = LoopConfig {
                middleware,
                ..LoopConfig::default()
            };
            config.validate()
        };
        let set = MiddlewareSet::new().with_chat(Pass).with_tool(Pass);
        assert!(check(set.clone()).is_ok());
        let error = check(set.with_agent(Pass)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Middleware);
        let text = error.to_string();
        assert!(text.contains("cannot be partially installed"), "{text}");
    }
}
