//! A whole answer as JSON.

use agent_framework_core::types::{
    AgentResponse, Content, FinishReason, FunctionResult, JsonMap, MediaContent, Message, Raw,
    Role, UsageDetails,
};
use agent_framework_hosting_openai::responses::{ResponseHead, responses_from_run};
use serde_json::{Value, json};

use super::{answer, hello, item_types, payload, refusal, refused};

const DIAGNOSTIC: &str = "test-token-value at /srv/private/tool.py";

fn tool_message(contents: Vec<Content>) -> AgentResponse {
    AgentResponse::new(vec![Message::new(Role::TOOL, contents)])
}

/// A result with the real error of the function.
fn failed(result: FunctionResult, error: &str) -> AgentResponse {
    let result = FunctionResult {
        exception: Some(error.to_owned()),
        ..result
    };
    tool_message(vec![result.into()])
}

fn with(result: AgentResponse, key: &str, value: Value) -> AgentResponse {
    let mut result = result;
    result.additional_properties.insert(key.to_owned(), value);
    result
}

mod test_responses_run_helpers {
    use super::*;

    #[test]
    fn test_responses_from_run_returns_response_payload() {
        let payload = payload(&with(hello(), "model", json!("test-model")));
        assert_eq!(payload["id"], "resp_new");
        assert_eq!(payload["model"], "test-model");
        assert_eq!(payload["output"][0]["content"][0]["text"], "hello");
    }

    #[test]
    fn test_responses_from_run_reconstructs_refusal_content_from_marked_text() {
        let payload = payload(&answer(vec![refusal("I cannot help.")]));
        let expected = json!([{"type": "refusal", "refusal": "I cannot help."}]);
        assert_eq!(payload["output"][0]["content"], expected);
    }

    #[test]
    fn test_responses_from_run_preserves_message_boundaries() {
        let payload = payload(&AgentResponse::new(vec![
            Message::assistant("first"),
            Message::assistant("second"),
        ]));
        assert_eq!(payload["output"].as_array().unwrap().len(), 2);
        assert_eq!(payload["output"][0]["content"][0]["text"], "first");
        assert_eq!(payload["output"][1]["content"][0]["text"], "second");
    }

    #[test]
    fn test_responses_from_run_rejects_non_assistant_message_role() {
        let text = refused(&AgentResponse::new(vec![Message::user("hello")]));
        assert!(
            text.contains("require the `assistant` role; received 'user'"),
            "{text}"
        );
    }

    #[test]
    fn test_responses_from_run_preserves_tool_role_function_result() {
        let payload = payload(&tool_message(vec![Content::function_result(
            "call_1", "sunny",
        )]));
        assert_eq!(payload["output"].as_array().unwrap().len(), 1);
        let item = &payload["output"][0];
        assert_eq!(item["type"], "function_call_output");
        assert_eq!(item["call_id"], "call_1");
        assert!(item["id"].as_str().unwrap().starts_with("fcout_"));
        assert_eq!(
            item["output"],
            json!([{"type": "input_text", "text": "sunny"}])
        );
        assert_eq!(item["status"], "completed");
    }

    #[test]
    fn test_responses_from_run_generates_distinct_output_ids_for_reused_call_id() {
        let result = |text: &str| Message::tool(vec![Content::function_result("reused", text)]);
        let payload = payload(&AgentResponse::new(vec![result("first"), result("second")]));
        let (first, second) = (&payload["output"][0], &payload["output"][1]);
        assert_eq!(first["call_id"], "reused");
        assert_eq!(second["call_id"], "reused");
        assert!(first["id"].as_str().unwrap().starts_with("fcout_"));
        assert_ne!(first["id"], second["id"]);
    }

    #[test]
    fn test_responses_from_run_omits_internal_function_exception() {
        let result = FunctionResult::new("call_1", vec![Content::text("Error: Function failed.")]);
        let text = payload(&failed(result, DIAGNOSTIC)).to_string();
        assert!(text.contains("Error: Function failed."));
        assert!(!text.contains(DIAGNOSTIC));
    }

    #[test]
    fn test_responses_from_run_uses_generic_output_for_exception_only_result() {
        for diagnostic in [DIAGNOSTIC, ""] {
            let result = FunctionResult {
                call_id: "call_1".to_owned(),
                ..FunctionResult::default()
            };
            let payload = payload(&failed(result, diagnostic));
            assert_eq!(payload["output"][0]["output"], "Error: Function failed.");
            assert!(diagnostic.is_empty() || !payload.to_string().contains(diagnostic));
        }
    }

    #[test]
    fn test_responses_from_run_preserves_falsey_error_result() {
        for (value, expected) in [
            (json!(0), "0"),
            (json!(false), "false"),
            (json!([]), "[]"),
            (json!({}), "{}"),
        ] {
            let result = FunctionResult {
                call_id: "call_1".to_owned(),
                result: Some(value),
                ..FunctionResult::default()
            };
            let payload = payload(&failed(result, DIAGNOSTIC));
            assert_eq!(payload["output"][0]["output"], expected);
            assert!(!payload.to_string().contains(DIAGNOSTIC));
        }
    }

    #[test]
    fn test_responses_from_run_uses_generic_error_when_items_project_to_nothing() {
        let mut nothing = Content::uri("https://example.com", Some("image/png")).unwrap();
        *nothing.as_media_mut().unwrap() = MediaContent::default();
        let result = FunctionResult::new("call_1", vec![nothing]);
        let payload = payload(&failed(result, DIAGNOSTIC));
        assert_eq!(payload["output"][0]["output"], "Error: Function failed.");
        assert!(!payload.to_string().contains(DIAGNOSTIC));
    }

    #[test]
    fn test_responses_from_run_rejects_standalone_media() {
        let picture = Content::uri("https://example.com/cat.png", Some("image/png")).unwrap();
        let text = refused(&answer(vec![picture]));
        assert!(
            text.contains("no standard representation") && text.contains("uri"),
            "{text}"
        );
    }

    #[test]
    fn test_responses_from_run_preserves_multimodal_output_items() {
        let city = JsonMap::from_iter([("city".to_owned(), json!("Seattle"))]);
        let mut thought = Content::reasoning("checking");
        let agent_framework_core::types::ContentKind::Reasoning(reasoning) = &mut thought.kind
        else {
            panic!("{thought:?}");
        };
        reasoning.id = Some("rs_1".to_owned());
        let mut file = Content::hosted_file("file_pdf");
        if let agent_framework_core::types::ContentKind::HostedFile(file) = &mut file.kind {
            file.media_type = Some("application/pdf".to_owned());
        }
        let picture = Content::uri("https://example.com/cat.png", Some("image/png")).unwrap();
        let parts = vec![Content::text("caption"), picture, file];
        let payload = payload(&answer(vec![
            thought,
            Content::function_call("call_1", "collect_media", city),
            FunctionResult::new("call_1", parts).into(),
            Content::text("done"),
        ]));
        let output = &payload["output"];
        let expected = [
            "reasoning",
            "function_call",
            "function_call_output",
            "message",
        ];
        assert_eq!(item_types(output), expected);
        assert_eq!(output[0]["id"], "rs_1");
        assert_eq!(output[0]["content"][0]["text"], "checking");
        assert_eq!(output[1]["name"], "collect_media");
        assert_eq!(output[1]["arguments"], r#"{"city": "Seattle"}"#);
        let expected = json!([
            {"text": "caption", "type": "input_text"},
            {"detail": "auto", "type": "input_image", "image_url": "https://example.com/cat.png"},
            {"type": "input_file", "file_id": "file_pdf"},
        ]);
        assert_eq!(output[2]["output"], expected);
        assert_eq!(output[3]["content"][0]["text"], "done");
    }

    #[test]
    fn test_responses_from_run_preserves_status_metadata_and_usage() {
        let usage = UsageDetails::new()
            .with(UsageDetails::INPUT, 10)
            .with(UsageDetails::OUTPUT, 4)
            .with(UsageDetails::TOTAL, 14)
            .with(UsageDetails::CACHE_READ, 3)
            .with(UsageDetails::CACHE_CREATION, 1)
            .with(UsageDetails::REASONING, 2);
        let result = AgentResponse {
            finish_reason: Some(FinishReason::LENGTH),
            usage_details: Some(usage),
            ..answer(vec![Content::text("truncated")])
        };
        let payload = payload(&with(result, "metadata", json!({"tenant": "contoso"})));
        assert_eq!(payload["status"], "incomplete");
        assert_eq!(
            payload["incomplete_details"],
            json!({"reason": "max_output_tokens"})
        );
        assert_eq!(payload["metadata"], json!({"tenant": "contoso"}));
        let expected = json!({
            "input_tokens": 10,
            "input_tokens_details": {"cached_tokens": 3, "cache_write_tokens": 1},
            "output_tokens": 4,
            "output_tokens_details": {"reasoning_tokens": 2},
            "total_tokens": 14,
        });
        assert_eq!(payload["usage"], expected);
        assert_eq!(payload["output"][0]["status"], "incomplete");
    }

    #[test]
    fn test_responses_from_run_does_not_treat_user_metadata_status_as_transport_status() {
        let raw = json!({"status": "completed", "metadata": {"status": "gold"}});
        let result = AgentResponse {
            raw: Raw::new(json!({"raw_representation": raw})),
            ..hello()
        };
        let payload = payload(&with(result, "status", json!("gold")));
        assert_eq!(payload["status"], "completed");
        assert_eq!(payload["metadata"], json!({"status": "gold"}));
    }

    #[test]
    fn test_responses_from_run_rejects_invalid_metadata() {
        let text = refused(&with(hello(), "metadata", json!({"attempt": 1})));
        assert!(text.contains("metadata"), "{text}");
    }

    #[test]
    fn test_responses_from_run_maps_conversation_id() {
        let head = ResponseHead::new("resp_new", Some("conv_1"));
        let payload = responses_from_run(&hello(), &head).unwrap();
        assert_eq!(payload["conversation"], json!({"id": "conv_1"}));
    }

    #[test]
    fn test_responses_from_run_omits_conversation_when_absent() {
        assert!(payload(&hello()).get("conversation").is_none());
    }
}
