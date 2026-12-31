mod test_create_conversation_executor {
    use serde_json::json;

    use crate::support::flow::run;

    #[tokio::test]
    async fn test_basic_creation() {
        let action = json!({"kind": "CreateConversation", "conversationId": "Local.myConvId"});
        let ran = run(json!([action])).await;
        let id = ran.get("Local.myConvId").as_str().unwrap();
        assert_eq!(id.len(), 36);
        let made = &ran.get("System.conversations")[id];
        assert_eq!(made, &json!({"id": id, "messages": []}));
    }

    #[tokio::test]
    async fn test_no_conversation_id_param() {
        let ran = run(json!([{"kind": "CreateConversation"}])).await;
        // The new one, and the one that each workflow has.
        assert_eq!(
            ran.get("System.conversations").as_object().unwrap().len(),
            2
        );
    }

    #[tokio::test]
    async fn test_multiple_conversations() {
        let ran = run(json!([
            {"kind": "CreateConversation", "conversationId": "Local.conv1"},
            {"kind": "CreateConversation", "conversationId": "Local.conv2"},
        ]))
        .await;
        let ids = ["Local.conv1", "Local.conv2"].map(|name| ran.get(name).as_str().unwrap());
        assert_ne!(ids[0], ids[1]);
        let conversations = ran.get("System.conversations").as_object().unwrap();
        assert_eq!(conversations.len(), 3);
        assert!(ids.iter().all(|id| conversations.contains_key(*id)));
    }
}
