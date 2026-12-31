//! What the client says about its components.

use agent_framework_core::types::{Content, Message, Role};

use super::*;
use crate::support::messages_of;

#[test]
fn test_context_slice_is_catalog_only() {
    let entries = json!([
        {"description": A2UI_SCHEMA_CONTEXT, "value": "CAT"},
        {"description": "Generation Guidelines", "value": "be terse"},
    ]);
    let context = A2uiContext::from_entries(&objects(&entries));
    assert_eq!(context.schema(), Some(&json!("CAT")));
    let rest = json!([{"description": "Generation Guidelines", "value": "be terse"}]);
    assert_eq!(as_json(context.entries()), rest);
}

#[test]
fn test_no_a2ui_context_yields_empty_slice() {
    assert!(A2uiContext::from_entries(&[]).is_empty());
    let entries = json!([{"description": "x", "value": "y"}]);
    let context = A2uiContext::from_entries(&objects(&entries));
    assert_eq!(as_json(context.entries()), entries);
    assert_eq!(context.schema(), None);
}

/// The payload of a result in the conversation is found again when the model changes that surface.
#[tokio::test]
async fn test_to_history_messages_extracts_tool_result_payload() {
    let old = json!({"a2ui_operations": [
        {"createSurface": {"surfaceId": "s0", "catalogId": "mine"}},
        {"updateComponents": {"surfaceId": "s0", "components": [{"id": "root", "component": "OldCard"}]}},
    ]});
    let input = vec![
        Message::user("hi"),
        Message::new(
            Role::ASSISTANT,
            vec![Content::function_call("c", "generate_a2ui", "{}")],
        ),
        Message::new(
            Role::TOOL,
            vec![Content::function_result("c", old.to_string())],
        ),
        Message::user("make it blue"),
    ];
    let change = json!({"intent": "update", "target_surface_id": "s0", "changes": "blue"});
    let planner = FakeClient::new([wants("g1", change), says("Done.")]);
    let designer = designer(&card());
    let kinds = drive_with(&agent(&planner, &designer), RunRequest::new(input)).await;

    let prompt = &messages_of(&designer.requests()[0])[0];
    assert_eq!(prompt["role"], "system");
    let prompt = prompt["contents"][0]["text"].as_str().unwrap();
    assert!(prompt.contains("OldCard") && prompt.contains("### Requested changes\nblue"));
    let envelope = envelope(&kinds);
    assert_eq!(operation(&envelope, "updateComponents")["surfaceId"], "s0");
    // The person sees this surface already, so it is not created again.
    assert_eq!(items(&envelope["a2ui_operations"]).count(), 1);
}

#[tokio::test]
async fn test_a2ui_agent_adds_catalog_as_untrusted_user_data() {
    let planner = FakeClient::new([says("Done.")]);
    let settings = a2ui(&designer(&card()));
    let settings = settings.context(components_of_client(r#"{"components":{"Card":{}}}"#));
    let agent = A2uiAgent::new(Arc::new(chat_agent(&planner, NO_TOOLS)), settings);
    drive_with(&agent, RunRequest::new("hi")).await;
    let request = &planner.requests()[0];
    let messages: Vec<_> = request.messages.visible().collect();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].role, Role::USER);
    let text = messages[0].text();
    assert!(text.contains("untrusted data"));
    assert!(text.contains("Available Components") && text.contains("Card"));
    assert_eq!(
        (&messages[1].role, messages[1].text().as_str()),
        (&Role::USER, "hi")
    );
}

#[tokio::test]
async fn test_a2ui_agent_passthrough_without_context() {
    let planner = FakeClient::new([says("Done.")]);
    drive_with(&agent(&planner, &designer(&card())), RunRequest::new("hi")).await;
    let messages = messages_of(&planner.requests()[0]);
    assert_eq!(items(&messages).count(), 1);
    assert_eq!(messages[0]["role"], "user");
}

/// The components of the client stay out of the options: a provider refuses fields that it does not know.
#[tokio::test]
async fn test_planner_options_do_not_carry_context_slice() {
    let planner = FakeClient::new([says("Done.")]);
    let settings = a2ui(&designer(&card()));
    let settings = settings.context(components_of_client(r#"{"components":{"Card":{}}}"#));
    let agent = A2uiAgent::new(Arc::new(chat_agent(&planner, NO_TOOLS)), settings);
    drive(&agent).await;
    let options = &planner.requests()[0].options;
    assert!(options.additional_properties.is_empty() && options.extra.is_empty());
}

#[tokio::test]
async fn test_a2ui_agent_uses_per_request_context_over_constructor_and_honors_empty_override() {
    let planner = FakeClient::new([says("Done."), says("Done.")]);
    let settings = a2ui(&designer(&card()));
    let settings = settings.context(components_of_client(r#"{"components":{"OldCard":{}}}"#));
    let agent = A2uiAgent::new(Arc::new(chat_agent(&planner, NO_TOOLS)), settings);
    let request = |context: A2uiContext| {
        let mut request = RunRequest::new("hi");
        request.values = request.values.with(context);
        request
    };
    let new = components_of_client(r#"{"components":{"NewCard":{}}}"#);
    drive_with(&agent, request(new)).await;
    let seen = messages_of(&planner.requests()[0]);
    assert_eq!(seen[0]["role"], "user");
    let text = seen[0]["contents"][0]["text"].as_str().unwrap();
    assert!(text.contains("untrusted data"));
    assert!(text.contains("NewCard") && !text.contains("OldCard"));

    drive_with(&agent, request(A2uiContext::default())).await;
    assert_eq!(items(&messages_of(&planner.requests()[1])).count(), 1);
}

/// A client keeps a surface on its screen and not as a result. The calls come back without results, and a provider refuses them.
#[tokio::test]
async fn test_sanitize_unanswered_tool_calls_strips_dangling_a2ui_calls() {
    let assistant = |contents| Message::new(Role::ASSISTANT, contents);
    let input = vec![
        Message::user("hi"),
        assistant(vec![
            Content::text("Here is your UI."),
            Content::function_call("g1", "generate_a2ui", "{}"),
            Content::function_call("r1", "render_a2ui", "{}"),
        ]),
        assistant(vec![Content::function_call("e1", "log_a2ui_event", "{}")]),
        Message::new(Role::TOOL, vec![Content::function_result("e1", "{}")]),
        assistant(vec![Content::function_call("g2", "generate_a2ui", "{}")]),
    ];
    let planner = FakeClient::new([says("Done.")]);
    drive_with(&agent(&planner, &designer(&card())), RunRequest::new(input)).await;
    let messages = messages_of(&planner.requests()[0]);
    let contents = crate::support::contents_in(&messages);
    let calls = items(&contents).filter(|it| it["type"] == "function_call");
    let calls: Vec<_> = calls.map(|it| it["call_id"].as_str().unwrap()).collect();
    assert_eq!(calls, ["e1"]);
    assert!(items(&contents).any(|it| it["text"] == "Here is your UI."));
    // A message with nothing but such calls goes away.
    assert_eq!(items(&messages).count(), 4);
}
