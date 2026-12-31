mod test_declarative_action_executor_base {
    use agent_framework_core::types::Message;
    use serde_json::json;

    use crate::support::flow::Flow;

    fn flow() -> Flow {
        Flow::of(json!([{"kind": "SetValue", "path": "Local.x", "value": 1}]))
    }

    #[tokio::test]
    async fn test_ensure_state_initialized_with_dict_input() {
        let ran = flow().run(json!({"custom": "input"})).await;
        assert_eq!(ran.get("Workflow.Inputs"), &json!({"custom": "input"}));
    }

    #[tokio::test]
    async fn test_ensure_state_initialized_with_string_input() {
        let ran = flow().run("string trigger".to_owned()).await;
        assert_eq!(
            ran.get("Workflow.Inputs"),
            &json!({"input": "string trigger"})
        );
    }

    #[tokio::test]
    async fn test_ensure_state_initialized_with_message_input() {
        let mut message = Message::user("message trigger");
        message.message_id = Some("message-1".into());
        let ran = flow().run(message).await;
        assert_eq!(
            ran.get("Workflow.Inputs"),
            &json!({"input": "message trigger"})
        );
        let last = json!({"Text": "message trigger", "Id": "message-1"});
        assert_eq!(ran.get("System.LastMessage"), &last);
        assert_eq!(ran.get("System.LastMessageText"), "message trigger");
    }
}
