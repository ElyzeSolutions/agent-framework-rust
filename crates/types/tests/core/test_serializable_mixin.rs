//! JSON of an object. Python tests a base class with small classes; here the messages and answers show the same rules.

mod test_serialization_mixin {
    use std::collections::BTreeMap;

    use agent_framework_types::{AgentResponse, ChatResponse, Content, JsonMap, Message};
    use serde::Serialize;
    use serde_json::{Value, from_str, from_value, json, to_string, to_value};

    #[test]
    fn test_basic_serialization() {
        let message = Message::user("test").with_id("42");
        let data = to_value(&message).unwrap();
        assert_eq!(data["type"], "message");
        assert_eq!(data["contents"][0]["text"], "test");
        assert_eq!(data["message_id"], "42");

        let restored: Message = from_value(data).unwrap();
        assert_eq!(restored.text(), "test");
        assert_eq!(restored.message_id.as_deref(), Some("42"));
    }

    #[test]
    fn test_default_exclude_serialization() {
        let mut response = ChatResponse::new(vec![Message::assistant("test")]);
        response.additional_properties = JsonMap::from_iter([("secret".into(), json!("hidden"))]);
        let data = to_value(&response).unwrap();
        assert!(data.get("additional_properties").is_none());
        assert!(!data.to_string().contains("hidden"), "{data}");
        assert_eq!(data["messages"][0]["contents"][0]["text"], "test");
    }

    #[test]
    fn test_exclude_none_in_to_dict() {
        let data = to_value(Message::user("test")).unwrap();
        assert_eq!(data["role"], "user");
        assert!(data.get("author_name").is_none());
        assert!(data.get("message_id").is_none());
    }

    #[test]
    fn test_to_dict_with_nested_serialization_protocol() {
        let mut response = AgentResponse::new(vec![Message::assistant("inner_test")]);
        response.response_id = Some("outer_test".into());
        let data = to_value(&response).unwrap();
        assert_eq!(data["response_id"], "outer_test");
        assert_eq!(data["messages"][0]["contents"][0]["text"], "inner_test");
    }

    #[test]
    fn test_to_dict_with_list_of_serialization_protocol() {
        let items = vec![Content::text("item1"), Content::text("item2")];
        let data = to_value(Message::tool(items)).unwrap();
        assert_eq!(data["contents"].as_array().unwrap().len(), 2);
        assert_eq!(data["contents"][0]["text"], "item1");
        assert_eq!(data["contents"][1]["text"], "item2");
    }

    #[test]
    fn test_to_dict_with_dict_containing_serialization_protocol() {
        let items = BTreeMap::from([("a", Message::user("item1")), ("b", Message::user("item2"))]);
        let data = to_value(items).unwrap();
        assert_eq!(data["a"]["contents"][0]["text"], "item1");
        assert_eq!(data["b"]["contents"][0]["text"], "item2");
    }

    #[test]
    fn test_to_dict_recursively_serializes_nested_containers() {
        #[derive(Serialize)]
        struct Container {
            payload: BTreeMap<&'static str, Vec<BTreeMap<&'static str, Vec<Content>>>>,
        }

        let group = BTreeMap::from([("items", vec![Content::text("item1")])]);
        let container = Container {
            payload: BTreeMap::from([("groups", vec![group])]),
        };
        let data = to_value(&container).unwrap();
        assert_eq!(data["payload"]["groups"][0]["items"][0]["text"], "item1");
        let text = to_string(&container).unwrap();
        assert_eq!(from_str::<Value>(&text).unwrap(), data);
    }

    #[test]
    fn test_from_dict_without_type_in_data() {
        let message: Message = from_value(json!({"role": "user", "contents": ["test"]})).unwrap();
        assert_eq!(message.text(), "test");
        assert_eq!(to_value(message).unwrap()["type"], "message");
    }

    #[test]
    fn test_from_dict_rejects_mismatched_type() {
        let data = json!({"type": "function_tool", "role": "user"});
        let error = from_value::<Message>(data).unwrap_err().to_string();
        assert!(
            error.contains("Type mismatch: expected 'message', got 'function_tool'"),
            "{error}"
        );
    }

    #[test]
    fn test_from_json_rejects_mismatched_type() {
        let data = r#"{"type": "some_other_type", "role": "user", "contents": ["x"]}"#;
        let error = from_str::<Message>(data).unwrap_err().to_string();
        assert!(error.contains("Type mismatch"), "{error}");
    }

    #[test]
    fn test_from_json() {
        let data = r#"{"type": "message", "role": "user", "contents": ["test_value"]}"#;
        assert_eq!(from_str::<Message>(data).unwrap().text(), "test_value");
    }
}
