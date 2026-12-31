//! What of a message goes to the service.

mod test_scoped_content_processor {
    use agent_framework_core::types::{Annotation, Content, ErrorKind, Message, Role};
    use agent_framework_purview::{PurviewFailure, PurviewSettings};
    use agent_framework_testkit::HttpReply;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::{Value, json};

    use crate::support::{
        Answers, Graph, PROCESS, TENANT, USER, application, person, settings, upload,
    };

    const SECRET: &[u8] = b"credit card 4532667785213500";

    /// The contents that the service gets for one message.
    async fn sent(contents: Vec<Content>) -> Vec<Value> {
        let graph = Graph::new(Answers::default());
        let processor = graph.processor(&person(USER), settings());
        let message = Message::new(Role::USER, contents);
        upload(&processor, &[message]).await.unwrap();
        graph.contents()
    }

    fn text(content: &Value) -> &str {
        assert_eq!(content["@odata.type"], "microsoft.graph.textContent");
        content["data"].as_str().unwrap()
    }

    #[tokio::test]
    async fn test_process_messages_with_defaults() {
        let graph = Graph::new(Answers::default());
        let processor = graph.processor(&person(USER), settings());
        let messages = [Message::user("Hello"), Message::assistant("Hi there")];
        let verdict = upload(&processor, &messages).await.unwrap();
        assert!(!verdict.is_blocked);
        let contents = graph.contents();
        assert_eq!(
            [text(&contents[0]), text(&contents[1])],
            ["Hello", "Hi there"]
        );
    }

    #[tokio::test]
    async fn test_process_messages_blocks_content() {
        let block = json!([{"action": "blockAccess", "restrictionAction": "block"}]);
        let graph = Graph::new(Answers {
            process: HttpReply::json(&json!({"policyActions": block})),
            ..Answers::default()
        });
        let processor = graph.processor(&person(USER), settings());
        let messages = [Message::user("Sensitive content"), Message::user("more")];
        let verdict = upload(&processor, &messages).await.unwrap();
        assert!(verdict.is_blocked);
        assert_eq!(verdict.user_id.as_deref(), Some(USER));
        assert_eq!(graph.count(PROCESS), 1, "one reason is enough");
    }

    #[tokio::test]
    async fn test_map_messages_creates_requests() {
        let graph = Graph::new(Answers::default());
        let processor = graph.processor(&person(USER), settings());
        let message = Message::user("Test message")
            .with_id("msg-123")
            .with_author(USER);
        let verdict = upload(&processor, &[message]).await.unwrap();
        assert_eq!(verdict.user_id.as_deref(), Some(USER));

        let request = graph.requests(PROCESS).remove(0);
        assert_eq!(
            request.path,
            format!("users/{USER}/dataSecurityAndGovernance/processContent")
        );
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(
            (&body["user_id"], &body["tenant_id"]),
            (&json!(USER), &json!(TENANT))
        );
        let entry = &body["contentToProcess"]["contentEntries"][0];
        assert_eq!(entry["identifier"], "msg-123");
        assert_eq!(entry["name"], "Agent Framework Message msg-123");
        assert!(entry["correlationId"].as_str().unwrap().ends_with("@AF"));
        assert!(entry["sequenceNumber"].as_i64().unwrap() > 621_355_968_000_000_000);
    }

    #[tokio::test]
    async fn test_map_messages_submits_each_content_item_in_separate_request() {
        let contents = sent(vec![
            Content::data(SECRET, "application/octet-stream"),
            Content::function_call("call-1", "send_email", r#"{"body": "ssn 120-98-1437"}"#),
            Content::function_result("call-1", "account 999-12345"),
        ])
        .await;
        assert_eq!(contents.len(), 3);
        assert_eq!(contents[0]["@odata.type"], "microsoft.graph.binaryContent");
        assert_eq!(contents[0]["data"], STANDARD.encode(SECRET));
        let call = text(&contents[1]);
        assert!(
            call.contains("send_email") && call.contains("120-98-1437"),
            "{call}"
        );
        assert!(text(&contents[2]).contains("999-12345"));
    }

    #[tokio::test]
    async fn test_map_messages_submits_annotations_for_evaluation() {
        let note = json!({"type": "citation", "title": "cited-title-111"});
        let note: Annotation = serde_json::from_value(note).unwrap();
        let mut content = Content::text("see sources");
        content.annotations = Some(vec![note]);
        let contents = sent(vec![content]).await;
        assert_eq!(contents.len(), 2);
        assert_eq!(text(&contents[0]), "see sources");
        assert!(text(&contents[1]).contains("cited-title-111"));
    }

    #[tokio::test]
    async fn test_map_messages_skips_empty_text_and_data() {
        let empty = Content::data(b"", "application/octet-stream");
        assert_eq!(
            sent(vec![Content::text(""), empty]).await,
            Vec::<Value>::new()
        );
    }

    #[tokio::test]
    async fn test_map_messages_decodes_data_uri_with_media_type_parameters() {
        let content = Content::data(SECRET, "text/plain;charset=utf-8");
        let uri = &content.as_media().unwrap().uri;
        assert!(
            uri.starts_with("data:text/plain;charset=utf-8;base64,"),
            "{uri}"
        );
        let contents = sent(vec![content]).await;
        assert_eq!(contents[0]["data"], STANDARD.encode(SECRET));
    }

    #[tokio::test]
    async fn test_map_messages_submits_additional_properties_on_structured_content() {
        let hidden = |mut content: Content, text: &str| {
            content
                .additional_properties
                .insert("hidden".to_owned(), json!(text));
            content
        };
        let call = Content::function_call("call-1", "send_email", r#"{"body": "hello"}"#);
        let result = Content::function_result("call-1", "ok");
        let contents = sent(vec![
            hidden(call, "ssn 120-98-1437"),
            hidden(result, "card 4532667785213500"),
        ])
        .await;
        assert!(text(&contents[0]).contains("120-98-1437"));
        assert!(text(&contents[0]).contains("send_email"));
        assert!(text(&contents[1]).contains("4532667785213500"));
    }

    #[tokio::test]
    async fn test_map_messages_without_defaults_gets_token_info() {
        let mut settings = PurviewSettings::new("Test App");
        settings.tenant_id = Some(TENANT.to_owned());
        let graph = Graph::new(Answers::default());
        let processor = graph.processor(&person(USER), settings);
        let verdict = upload(&processor, &[Message::user("Test")]).await.unwrap();
        assert!(verdict.user_id.is_some());
        let body: Value = serde_json::from_slice(&graph.requests(PROCESS)[0].body).unwrap();
        let app = &body["contentToProcess"]["protectedAppMetadata"]["applicationLocation"];
        assert_eq!(app["value"], TENANT, "the application of the token");
    }

    #[tokio::test]
    async fn test_map_messages_raises_on_missing_tenant_id() {
        let mut claims = application();
        claims["tid"] = Value::Null;
        let graph = Graph::new(Answers::default());
        let processor = graph.processor(&claims, PurviewSettings::new("Test App"));
        let error = upload(&processor, &[Message::user("Test")])
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::Request));
        assert!(error.to_string().contains("Tenant id required"), "{error}");
    }
}
