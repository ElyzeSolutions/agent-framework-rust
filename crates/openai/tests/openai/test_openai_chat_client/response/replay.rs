//! The next request sends an answer back as the service gave it.
//!
//! Python calls private methods for one content. Here the client writes the whole request.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Content, Message, Role, SafetyCheck};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery};
use agent_framework_openai::client::{Environment, OpenAiChatClient, OpenAiChatClientBuilder};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::answers::{
    added, answer, contents, delta, done, only, read, run, stream, to_json, types, update, whole,
    with, with_local_shell,
};

mod reasoning;

fn builder() -> OpenAiChatClientBuilder {
    let builder = OpenAiChatClient::builder().environment(Environment::empty());
    builder.model("test-model")
}

fn stateless() -> ChatOptions {
    ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    }
}

fn written(messages: Vec<Message>, options: ChatOptions) -> Value {
    let client = builder().api_key("test-key").build().unwrap();
    let request = ChatRequest::new(messages, options);
    client.prepare(&request).unwrap().to_json().unwrap()
}

/// The items of the next request for these messages.
fn replayed(messages: &[Message]) -> Value {
    written(messages.to_vec(), stateless())["input"].take()
}

/// The item of the next request for this content.
fn replayed_item(role: Role, content: &Content) -> Value {
    let input = replayed(&[Message::new(role, vec![content.clone()])]);
    let [item] = <[_; 1]>::try_from(input.as_array().unwrap().clone()).unwrap();
    item
}

/// A service with one answer for each request.
#[derive(Clone, Default)]
struct Service {
    answers: Arc<Mutex<Vec<String>>>,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl Transport for Service {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let request = serde_json::from_slice(&request.body).unwrap();
        self.requests.lock().unwrap().push(request);
        let answer = self.answers.lock().unwrap().remove(0);
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), Body::full(answer));
        Box::pin(async { Ok(answer) })
    }
}

/// Sends a message, and then the messages that `next` makes from the answer. Gives the first answer and the second request.
fn talk(
    first: String,
    delivery: Delivery,
    options: ChatOptions,
    next: impl FnOnce(&ChatResponse) -> Vec<Message>,
) -> (ChatResponse, Value) {
    let service = Service::default();
    let second = with(json!({"id": "resp-2"})).to_string();
    service.answers.lock().unwrap().extend([first, second]);
    let client = builder().transport(service.clone()).build().unwrap();
    let ask = |messages, delivery| {
        let request = ChatRequest::new(messages, options.clone()).with_delivery(delivery);
        run(async { client.respond(request).finish().await }).unwrap()
    };
    let answer = ask(vec![Message::user("Think about this")], delivery);
    ask(next(&answer), Delivery::Whole);
    let mut requests = service.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    (answer, requests.remove(1))
}

#[test]
fn test_parse_and_replay_preserves_real_assistant_logprobs() {
    let logprobs = json!([{
        "token": "hello",
        "bytes": [104, 101, 108, 108, 111],
        "logprob": -0.1,
        "top_logprobs": [],
    }]);
    let text = json!({
        "type": "output_text",
        "text": "hello",
        "annotations": [],
        "logprobs": logprobs,
    });
    let contents = contents(json!([{"type": "message", "content": [text]}]));
    let text = only(&contents);
    assert_eq!(text.additional_properties["logprobs"], logprobs);
    let item = replayed_item(Role::ASSISTANT, text);
    assert_eq!(item["content"][0]["logprobs"], logprobs);
}

fn token(item_id: &str, logprob: &Value) -> Value {
    let mut event = delta("output_text", item_id, logprob["token"].as_str().unwrap());
    event["logprobs"] = json!([logprob]);
    event
}

#[test]
fn test_streaming_parse_and_replay_preserves_all_real_assistant_logprobs() {
    let logprobs = json!([
        {"token": "hel", "bytes": [104, 101, 108], "logprob": -0.1, "top_logprobs": []},
        {"token": "lo", "bytes": [108, 111], "logprob": -0.2, "top_logprobs": []},
    ]);
    let read = stream(&[token("msg-1", &logprobs[0]), token("msg-1", &logprobs[1])]);
    for (index, update) in read.updates.iter().enumerate() {
        let props = &only(&update.contents).additional_properties;
        assert_eq!(props["logprobs"], json!([logprobs[index]]));
    }
    let contents = read.contents();
    let text = only(&contents);
    assert_eq!(text.as_text(), Some("hello"));
    assert_eq!(text.additional_properties["logprobs"], logprobs);
    let item = replayed_item(Role::ASSISTANT, text);
    assert_eq!(item["content"][0]["logprobs"], logprobs);
}

#[test]
fn test_streaming_parse_and_replay_scopes_logprobs_to_output_messages() {
    let logprobs = [
        json!([
            {"token": "first", "bytes": [102], "logprob": -0.1, "top_logprobs": []},
            {"token": " message", "bytes": [109], "logprob": -0.2, "top_logprobs": []},
        ]),
        json!([
            {"token": "second", "bytes": [115], "logprob": -0.3, "top_logprobs": []},
            {"token": " message", "bytes": [109], "logprob": -0.4, "top_logprobs": []},
        ]),
    ];
    let mut events = Vec::new();
    for (index, tokens) in logprobs.iter().enumerate() {
        for logprob in tokens.as_array().unwrap() {
            let mut event = token(&format!("message_{index}"), logprob);
            event["output_index"] = json!(index);
            events.push(event);
        }
    }
    let read = stream(&events);
    let messages = &read.answer().messages;
    let replayed = replayed(messages);
    assert_eq!(messages.len(), 2);
    for (index, message) in messages.iter().enumerate() {
        let id = format!("message_{index}");
        assert_eq!(message.message_id, Some(id));
        assert_eq!(message.text(), ["first message", "second message"][index]);
        let props = &message.contents[0].additional_properties;
        assert_eq!(props["openai"]["logprobs"], logprobs[index]);
        assert_eq!(replayed[index]["content"][0]["logprobs"], logprobs[index]);
    }
}

#[test]
fn test_empty_local_shell_call_replays_with_empty_output() {
    let cases = [json!(null), json!(4096)].into_iter().flat_map(|limit| {
        let environments = [json!({"type": "local"}), json!(null)];
        environments.map(|environment| (limit.clone(), environment))
    });
    for (limit, environment) in cases {
        let item = json!({
            "type": "shell_call",
            "id": "sh_empty",
            "call_id": "call_empty",
            "status": "completed",
            "action": {"commands": [], "max_output_length": limit},
            "environment": environment,
        });
        let answer = read(&answer(json!([item])), &with_local_shell()).unwrap();
        let message = &answer.messages[0];
        assert_eq!(
            types(&message.contents),
            ["shell_tool_call", "shell_tool_result"]
        );
        let mut restored = message.clone();
        let saved = serde_json::to_string(message).unwrap();
        restored.contents[1] = serde_json::from_str::<Message>(&saved)
            .unwrap()
            .contents
            .remove(1);
        for message in [message, &restored] {
            for conversation_id in [None, Some("resp_before".to_owned())] {
                let is_stored = conversation_id.is_some();
                let options = ChatOptions {
                    conversation_id,
                    ..ChatOptions::default()
                };
                let request = written(vec![message.clone(), Message::user("Continue")], options);
                check_empty_shell(&request, is_stored, &limit);
            }
        }
    }
}

fn check_empty_shell(request: &Value, is_stored: bool, limit: &Value) {
    let input = request["input"].as_array().unwrap();
    let of = |kind: &str| -> Vec<_> { input.iter().filter(|item| item["type"] == kind).collect() };
    let calls = of("shell_call");
    assert_eq!(calls.len(), usize::from(!is_stored));
    for call in calls {
        assert_eq!(call["call_id"], "call_empty");
        assert_eq!(call["action"]["commands"], json!([]));
    }
    let mut output = json!({"type": "shell_call_output", "call_id": "call_empty", "output": []});
    if !limit.is_null() {
        output["max_output_length"] = limit.clone();
    }
    assert_eq!(of("shell_call_output"), [&output]);
}

/// The service runs the call, so the program sends only the decision of the person.
#[test]
fn test_end_to_end_mcp_approval_flow() {
    let first = answer(json!([{
        "type": "mcp_approval_request",
        "id": "approval-1",
        "name": "do_sensitive_action",
        "arguments": r#"{"arg": "value"}"#,
        "server_label": "My_MCP",
    }]));
    let next = |answer: &ChatResponse| {
        let content = &answer.messages[0].contents[0];
        let request = content.as_approval_request().unwrap();
        assert_eq!(request.id, "approval-1");
        let call = Some((*request.function_call).clone());
        let approval = Content::approval_response(request.id.clone(), true, call);
        vec![Message::new(Role::USER, vec![approval])]
    };
    let options = ChatOptions {
        conversation_id: Some("test-id".into()),
        ..ChatOptions::default()
    };
    let (_, request) = talk(first.to_string(), Delivery::Whole, options, next);
    let expected = json!([{
        "type": "mcp_approval_response",
        "approval_request_id": "approval-1",
        "approve": true,
    }]);
    assert_eq!(request["input"], expected);
}

#[test]
fn test_preview_computer_action_normalizes_to_ordered_actions() {
    let item = json!({
        "type": "computer_call",
        "id": "cu_preview",
        "call_id": "call_preview",
        "action": {"type": "screenshot"},
        "pending_safety_checks": [],
        "status": "completed",
    });
    let contents = contents(json!([item]));
    let call = only(&contents);
    assert_eq!(to_json(call)["actions"], json!([{"type": "screenshot"}]));
    // Without its screenshot the service refuses the call, so both are in the next request.
    let screenshot =
        json!({"type": "computer_screenshot", "image_url": "https://example.com/s.png"});
    let output =
        json!({"type": "computer_call_output", "call_id": "call_preview", "output": screenshot});
    let answer = whole(json!([item, output]));
    assert_eq!(replayed(&answer.messages)[0], item);
}

#[test]
fn test_parse_computer_output_preserves_content_and_explicit_acknowledgments() {
    for (screenshot, expected) in [
        (json!({"image_url": "data:image/png;base64,YWJj"}), "data"),
        (json!({"image_url": "https://example.com/s.png"}), "uri"),
        (json!({"file_id": "file_1"}), "hosted_file"),
    ] {
        let mut screenshot = screenshot;
        screenshot["type"] = json!("computer_screenshot");
        let item = json!({
            "type": "computer_call_output",
            "id": "cco_1",
            "call_id": "call_1",
            "output": screenshot,
            "acknowledged_safety_checks": [{"id": "check_1"}],
            "status": "completed",
        });
        let contents = contents(json!([item]));
        let content = only(&contents);
        let result = to_json(content);
        assert_eq!(result["type"], "computer_tool_result");
        assert_eq!(result["id"], "cco_1");
        assert_eq!(result["call_id"], "call_1");
        assert_eq!(result["screenshot"]["type"], expected);
        let check = SafetyCheck {
            id: "check_1".into(),
            ..SafetyCheck::default()
        };
        let typed = content.as_computer_result().unwrap();
        assert_eq!(typed.acknowledged_safety_checks, Some(vec![check]));
        let props = &content.additional_properties;
        assert!(!props.contains_key("acknowledged_safety_checks"));
        assert_eq!(replayed_item(Role::TOOL, content), item);
    }
}

#[test]
fn test_function_call_output_rich_parts_roundtrip() {
    // The service gets the same part again, besides the parts with a second value here.
    for (part, expected) in [
        (json!({"type": "input_file", "file_id": "file-abc"}), None),
        (
            json!({"type": "input_file", "file_id": "file-photo", "filename": "photo.jpg"}),
            Some(json!({"type": "input_file", "file_id": "file-photo"})),
        ),
        (
            json!({"type": "input_image", "file_id": "file-image", "detail": "high"}),
            None,
        ),
        (
            json!({"type": "input_image", "image_url": "https://example.com/image?id=1", "detail": "high"}),
            None,
        ),
        (
            json!({"type": "input_image", "image_url": "https://example.com/chart.png", "detail": "low"}),
            None,
        ),
        (
            json!({"type": "input_file", "file_data": "YWJj", "filename": "scan.jpg"}),
            Some(json!({
                "type": "input_file",
                "file_data": "data:image/jpeg;base64,YWJj",
                "filename": "scan.jpg",
            })),
        ),
        (
            json!({
                "type": "input_file",
                "file_data": "data:text/plain;base64,YWJj",
                "filename": "note.txt",
            }),
            None,
        ),
        (
            json!({"type": "input_file", "file_url": "https://example.com/report.pdf"}),
            None,
        ),
        (
            json!({"type": "input_file", "file_url": "https://example.com/photo.jpg"}),
            None,
        ),
        (
            json!({"type": "input_file", "file_url": "https://example.com/download?id=1"}),
            None,
        ),
    ] {
        let expected = expected.unwrap_or_else(|| part.clone());
        let text = json!({"type": "input_text", "text": "See attachment."});
        check_rich_parts(json!([part]), &json!([expected]));
        check_rich_parts(json!([text, part]), &json!([text, expected]));
    }
}

fn check_rich_parts(output: Value, expected: &Value) {
    let item = json!({
        "type": "function_call_output",
        "id": "fco_rich",
        "call_id": "call_rich",
        "status": "completed",
        "output": output,
    });
    for contents in [
        contents(json!([item])),
        update(added(&item)).contents,
        update(done(&item)).contents,
    ] {
        let replayed = replayed_item(Role::ASSISTANT, only(&contents));
        let expected = json!({
            "type": "function_call_output",
            "call_id": "call_rich",
            "output": expected,
        });
        assert_eq!(replayed, expected);
    }
}

/// One agent finds a file, and the next agent gets its answer. The service refuses a file in the text of an assistant.
#[test]
fn test_streamed_file_citation_roundtrips_as_assistant_history() {
    let citation = json!({
        "type": "file_citation",
        "file_id": "file-xyz789",
        "filename": "guidelines.md",
        "index": 12,
    });
    let read = stream(&[
        delta(
            "output_text",
            "item_1",
            "According to the docs, the answer is X.",
        ),
        json!({
            "type": "response.output_text.annotation.added",
            "annotation_index": 0,
            "annotation": citation,
        }),
    ]);
    let updates = read.updates.iter();
    let contents = updates.flat_map(|update| update.contents.clone()).collect();
    let separate = [Message::new(Role::ASSISTANT, contents)];
    for messages in [&separate, read.answer().messages.as_slice()] {
        let input = replayed(messages);
        assert_eq!(input.as_array().unwrap().len(), 1);
        let parts = input[0]["content"].as_array().unwrap();
        assert!(parts.iter().all(|part| part["type"] == "output_text"));
        let mut annotations = parts
            .iter()
            .flat_map(|it| it["annotations"].as_array().unwrap());
        assert!(
            annotations.any(|it| it["type"] == "file_citation" && it["file_id"] == "file-xyz789")
        );
    }
}
