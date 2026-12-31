mod test_message_text {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_message_text_from_string() {
        assert_eq!(value("MessageText(\"Hello\")", json!({})), "Hello");
    }

    #[test]
    fn test_message_text_from_single_dict() {
        let message = json!({"m": {"role": "assistant", "content": "Hello world"}});
        assert_eq!(value("MessageText(m)", message), "Hello world");
    }

    #[test]
    fn test_message_text_from_none() {
        assert_eq!(value("MessageText(m)", json!({"m": null})), "");
    }

    #[test]
    fn test_message_text_empty_list() {
        assert_eq!(value("MessageText(m)", json!({"m": []})), "");
    }
}

mod test_message_text_edge_cases {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_message_text_dict_with_text_attr_content() {
        let message =
            json!({"m": {"role": "assistant", "content": {"text": "Hello from text attr"}}});
        assert_eq!(value("MessageText(m)", message), "Hello from text attr");
    }

    #[test]
    fn test_message_text_dict_content_non_string() {
        let message = json!({"m": {"role": "assistant", "content": 42}});
        assert_eq!(value("MessageText(m)", message), "42");
    }

    #[test]
    fn test_message_text_object_with_text_attr() {
        let message = json!({"m": {"text": "Direct text"}});
        assert_eq!(value("MessageText(m)", message), "Direct text");
    }

    #[test]
    fn test_message_text_object_with_content_attr() {
        let message = json!({"m": {"content": "Direct content"}});
        assert_eq!(value("MessageText(m)", message), "Direct content");
    }

    #[test]
    fn test_message_text_object_with_non_string_content() {
        assert_eq!(value("MessageText(m)", json!({"m": {"content": null}})), "");
    }

    #[test]
    fn test_message_text_list_with_empty_content_object() {
        assert_eq!(
            value("MessageText(m)", json!({"m": [{"content": null}]})),
            ""
        );
    }
}

mod test_user_message {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_user_message_creates_dict() {
        let expected = json!({"role": "user", "text": "Hello"});
        assert_eq!(value("UserMessage(\"Hello\")", json!({})), expected);
    }

    #[test]
    fn test_user_message_with_none() {
        let expected = json!({"role": "user", "text": ""});
        assert_eq!(value("UserMessage(Blank())", json!({})), expected);
    }
}

mod test_assistant_message {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_assistant_message_creates_dict() {
        let expected = json!({"role": "assistant", "text": "Hello"});
        assert_eq!(value("AssistantMessage(\"Hello\")", json!({})), expected);
    }
}

mod test_system_message {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_system_message_creates_dict() {
        let expected = json!({"role": "system", "text": "You are helpful"});
        let message = value("SystemMessage(\"You are helpful\")", json!({}));
        assert_eq!(message, expected);
    }
}

mod test_agent_message {
    use serde_json::json;

    use crate::support::value;

    #[test]
    fn test_agent_message_creates_dict() {
        let expected = json!({"role": "assistant", "text": "Hello"});
        assert_eq!(value("AgentMessage(\"Hello\")", json!({})), expected);
    }

    #[test]
    fn test_agent_message_with_none() {
        let expected = json!({"role": "assistant", "text": ""});
        assert_eq!(value("AgentMessage(Blank())", json!({})), expected);
    }
}
