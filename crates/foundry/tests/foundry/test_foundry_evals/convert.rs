//! Messages in the form of the service.

use agent_framework_core::types::{Content, JsonMap, Message, Role};
use serde_json::{Value, json};

use crate::evals::converted;
use crate::requests::map;

fn call(id: &str, name: &str, arguments: Value) -> Content {
    let arguments = match arguments {
        Value::Object(map) => map,
        _ => JsonMap::new(),
    };
    Content::function_call(id, name, arguments)
}

fn result(id: &str, value: Value) -> Content {
    let json = json!({"type": "function_result", "call_id": id, "result": value});
    Content::from_json(map(json)).unwrap()
}

fn one(role: Role, contents: Vec<Content>) -> Value {
    let found = converted(vec![Message::new(role, contents)]);
    let [message] = <[_; 1]>::try_from(found).unwrap();
    message
}

fn text(text: &str) -> Value {
    json!([{"type": "text", "text": text}])
}

mod test_convert_message {
    use super::*;

    #[test]
    fn test_user_text_message() {
        let found = one(Role::USER, vec![Content::text("Hello, world!")]);
        assert_eq!(
            found,
            json!({"role": "user", "content": text("Hello, world!")})
        );
    }

    #[test]
    fn test_system_message() {
        let found = one(Role::SYSTEM, vec![Content::text("You are helpful.")]);
        let expected = json!({"role": "system", "content": text("You are helpful.")});
        assert_eq!(found, expected);
    }

    #[test]
    fn test_assistant_text_message() {
        let found = one(Role::ASSISTANT, vec![Content::text("Here is the answer.")]);
        let expected = json!({"role": "assistant", "content": text("Here is the answer.")});
        assert_eq!(found, expected);
    }

    #[test]
    fn test_assistant_with_tool_call() {
        let arguments = r#"{"location": "Seattle"}"#;
        let call = json!({"type": "function_call", "call_id": "call_1", "name": "get_weather", "arguments": arguments});
        let call = Content::from_json(map(call)).unwrap();
        let expected = json!({
            "type": "tool_call",
            "tool_call_id": "call_1",
            "name": "get_weather",
            "arguments": {"location": "Seattle"},
        });
        let found = one(Role::ASSISTANT, vec![call]);
        assert_eq!(found, json!({"role": "assistant", "content": [expected]}));
    }

    #[test]
    fn test_assistant_with_zero_argument_tool_call() {
        let call =
            json!({"type": "function_call", "call_id": "call_3", "name": "get_site_summary"});
        let call = Content::from_json(map(call)).unwrap();
        let found = one(Role::ASSISTANT, vec![call]);
        assert_eq!(found["content"][0]["type"], "tool_call");
        assert_eq!(found["content"][0]["arguments"], json!({}));
    }

    #[test]
    fn test_assistant_text_and_tool_call() {
        let call = call("call_2", "search", json!({"query": "flights"}));
        let contents = vec![Content::text("Let me check that."), call];
        let found = one(Role::ASSISTANT, contents);
        assert_eq!(found["content"][0], text("Let me check that.")[0]);
        assert_eq!(found["content"][1]["type"], "tool_call");
        assert_eq!(
            found["content"][1]["arguments"],
            json!({"query": "flights"})
        );
    }

    #[test]
    fn test_tool_result_message() {
        let found = one(Role::TOOL, vec![result("call_1", "72°F, sunny".into())]);
        let expected = json!({
            "role": "tool",
            "tool_call_id": "call_1",
            "content": [{"type": "tool_result", "tool_result": "72°F, sunny"}],
        });
        assert_eq!(found, expected);
    }

    #[test]
    fn test_multiple_tool_results() {
        let results = vec![result("call_1", "r1".into()), result("call_2", "r2".into())];
        let found = converted(vec![Message::new(Role::TOOL, results)]);
        let ids: Vec<_> = found.iter().map(|it| &it["tool_call_id"]).collect();
        assert_eq!(ids, ["call_1", "call_2"]);
    }

    #[test]
    fn test_non_string_result_kept_as_object() {
        let value = json!({"temp": 72, "unit": "F"});
        let found = one(Role::TOOL, vec![result("call_1", value.clone())]);
        let expected = json!([{"type": "tool_result", "tool_result": value}]);
        assert_eq!(found["content"], expected);
        let as_text = one(Role::TOOL, vec![result("call_1", value.to_string().into())]);
        assert_eq!(as_text["content"], expected);
    }

    #[test]
    fn test_empty_message() {
        let found = one(Role::USER, Vec::new());
        assert_eq!(found, json!({"role": "user", "content": text("")}));
    }

    #[test]
    fn test_user_image_from_data() {
        let image = Content::data(b"\x89PNG\r\n\x1a\n", "image/png");
        let part = one(Role::USER, vec![image])["content"][0].take();
        assert_eq!(part["type"], "input_image");
        let url = part["image_url"].as_str().unwrap();
        assert!(url.starts_with("data:image/png;base64,"), "{url}");
        assert_eq!(part["detail"], "auto");
    }

    #[test]
    fn test_user_image_from_uri() {
        let url = "https://example.com/photo.jpg";
        let found = one(
            Role::USER,
            vec![Content::uri(url, Some("image/jpeg")).unwrap()],
        );
        let expected = json!({"type": "input_image", "image_url": url, "detail": "auto"});
        assert_eq!(found["content"], json!([expected]));
    }

    #[test]
    fn test_user_image_uri_without_media_type() {
        let url = "https://example.com/pic.png";
        let image = Content::uri(url, None).unwrap();
        let found = one(Role::USER, vec![image]);
        let expected = json!([{"type": "input_image", "image_url": url}]);
        assert_eq!(found["content"], expected);
    }

    #[test]
    fn test_mixed_text_and_image() {
        let image = Content::uri("https://example.com/cat.jpg", Some("image/jpeg")).unwrap();
        let contents = vec![Content::text("What's in this image?"), image];
        let found = one(Role::USER, contents);
        assert_eq!(found["content"].as_array().unwrap().len(), 2);
        assert_eq!(found["content"][0], text("What's in this image?")[0]);
        assert_eq!(
            found["content"][1]["image_url"],
            "https://example.com/cat.jpg"
        );
    }
}

mod test_convert_messages {
    use super::*;

    #[test]
    fn test_full_conversation() {
        let call = call("c1", "get_weather", json!({"loc": "SEA"}));
        let found = converted(vec![
            Message::user("What's the weather?"),
            Message::new(Role::ASSISTANT, vec![call]),
            Message::new(Role::TOOL, vec![result("c1", "Sunny".into())]),
            Message::assistant("It's sunny in Seattle!"),
        ]);
        let roles: Vec<_> = found.iter().map(|it| &it["role"]).collect();
        assert_eq!(roles, ["user", "assistant", "tool", "assistant"]);
        assert_eq!(found[1]["content"][0]["name"], "get_weather");
        assert_eq!(found[2]["content"][0]["type"], "tool_result");
        assert_eq!(found[3]["content"], text("It's sunny in Seattle!"));
    }

    #[test]
    fn test_multimodal_conversation_preserves_images() {
        let url = "https://example.com/photo.jpg";
        let question = vec![
            Content::text("Describe this image"),
            Content::uri(url, Some("image/jpeg")).unwrap(),
        ];
        let answer = "This is a photo of a sunset over the ocean.";
        let found = converted(vec![
            Message::new(Role::USER, question),
            Message::assistant(answer),
        ]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0]["content"][0], text("Describe this image")[0]);
        assert_eq!(found[0]["content"][1]["image_url"], url);
        assert_eq!(found[1]["content"], text(answer));
    }
}
