//! What goes to the service, and for whom.

use agent_framework_core::types::{Annotation, Content, ErrorKind, Message, Role};
use agent_framework_purview::PurviewSettings;
use serde_json::{Value, json};

use crate::support::{
    Answers, Graph, PROCESS, TENANT, USER, application, person, settings, upload,
};

const OTHER: &str = "11111111-1111-1111-1111-111111111111";

fn from(role: Role, user_id: Option<&str>) -> Message {
    let message = Message::new(role, vec![Content::text("x")]);
    match user_id {
        Some(id) => message.with_property("userId", id),
        None => message,
    }
}

/// The texts that the service gets for one message of a model.
async fn texts(contents: Vec<Content>) -> Vec<String> {
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(&person(USER), settings());
    let message = Message::new(Role::ASSISTANT, contents);
    upload(&processor, &[message]).await.unwrap();
    let contents = graph.contents();
    let texts = contents
        .iter()
        .filter(|it| it["@odata.type"] == "microsoft.graph.textContent");
    texts
        .map(|it| it["data"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn process_messages_async_with_app_token_history_inherits_and_updates_message_user_ids_async()
{
    let messages = [
        from(Role::SYSTEM, None),
        from(Role::USER, Some(USER)),
        from(Role::ASSISTANT, None),
        from(Role::TOOL, None),
        from(Role::USER, Some(OTHER)),
        from(Role::ASSISTANT, None),
    ];
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(&application(), settings());
    let verdict = upload(&processor, &messages).await.unwrap();
    assert_eq!(graph.users(), [USER, USER, USER, USER, OTHER, OTHER]);
    assert_eq!(verdict.user_id.as_deref(), Some(OTHER));
}

#[tokio::test]
async fn process_messages_async_with_annotations_error_details_and_data_name_submits_them_for_evaluation_async()
 {
    let note =
        json!({"type": "citation", "title": "cited-title-111", "url": "https://example.com"});
    let note: Annotation = serde_json::from_value(note).unwrap();
    let mut text = Content::text("see sources");
    text.annotations = Some(vec![note]);
    let error = json!({"type": "error", "message": "failed", "error_details": "error-details-222"});
    let error: Content = serde_json::from_value(error).unwrap();
    let named = |data: &str, name: &str| -> Content {
        let uri = format!("data:application/octet-stream;base64,{data}");
        serde_json::from_value(json!({"type": "data", "uri": uri, "name": name})).unwrap()
    };
    let texts = texts(vec![
        text,
        error,
        named("AQID", "file-name-333.bin"),
        named("", "empty-file-name-444.bin"),
    ])
    .await;
    for expected in ["cited-title-111", "error-details-222"] {
        assert!(texts.iter().any(|it| it.contains(expected)), "{expected}");
    }
    for expected in ["file-name-333.bin", "empty-file-name-444.bin"] {
        assert!(texts.iter().any(|it| it == expected), "{expected}");
    }
}

/// A kind of content that this version does not know.
#[tokio::test]
async fn process_messages_async_with_unknown_content_subclass_submits_payload_for_evaluation_async()
{
    let unknown = json!({"type": "a_later_kind", "secret": "ssn 123-45-6789"});
    let unknown: Content = serde_json::from_value(unknown).unwrap();
    let texts = texts(vec![unknown]).await;
    assert_eq!(texts.len(), 1);
    assert!(texts[0].contains("123-45-6789"), "{}", texts[0]);
}

#[tokio::test]
async fn process_messages_async_submits_reasoning_uri_and_tool_result_for_evaluation_async() {
    let address = "https://assets.example.invalid/item.png";
    let message = Message::new(
        Role::ASSISTANT,
        vec![
            Content::reasoning("reasoning marker"),
            Content::uri(address, Some("image/png")).unwrap(),
            Content::function_result("test-call", "tool output marker"),
        ],
    )
    .with_property("userId", USER);
    let mut claims = application();
    claims["appid"] = json!("test-app");
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(&claims, PurviewSettings::new("TestApp"));
    let verdict = upload(&processor, &[message]).await.unwrap();
    assert!(!verdict.is_blocked);
    assert_eq!(verdict.user_id.as_deref(), Some(USER));
    assert_eq!(graph.users(), [USER; 3]);
    for request in graph.requests(PROCESS) {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let app = &body["contentToProcess"]["protectedAppMetadata"]["applicationLocation"];
        assert_eq!(app["value"], "test-app");
        assert_eq!(body["tenant_id"], TENANT);
    }
    let contents = graph.contents();
    let texts: Vec<_> = contents
        .iter()
        .map(|it| it["data"].as_str().unwrap())
        .collect();
    assert_eq!(texts[0], "reasoning marker");
    assert!(texts[1].contains("image/png") && texts[1].contains(address));
    assert!(texts[2].contains("tool output marker"));
}

#[tokio::test]
async fn process_messages_async_ignores_invalid_additional_properties_user_id_async() {
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(&application(), settings());
    let message = from(Role::USER, Some("not-a-guid"));
    let error = upload(&processor, &[message]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(
        error
            .to_string()
            .contains("No user id provided or inferred")
    );
    assert_eq!(graph.0.paths(), Vec::<String>::new());
}
