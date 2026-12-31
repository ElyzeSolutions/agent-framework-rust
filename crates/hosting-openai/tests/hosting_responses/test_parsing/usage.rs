//! The counts of an answer.

use agent_framework_core::types::{AgentResponse, Raw, UsageDetails};
use serde_json::{Value, json};

use super::{answer, hello, payload, refused};

fn native() -> Value {
    json!({
        "input_tokens": 7,
        "input_tokens_details": {"cached_tokens": 1, "cache_write_tokens": 0},
        "output_tokens": 2,
        "output_tokens_details": {"reasoning_tokens": 0},
        "total_tokens": 9,
    })
}

fn counted(counts: &Value, raw: Raw) -> AgentResponse {
    let counts: UsageDetails = serde_json::from_value(counts.clone()).unwrap();
    AgentResponse {
        usage_details: Some(counts),
        raw,
        ..hello()
    }
}

fn usage(counts: &Value) -> Option<Value> {
    payload(&counted(counts, Raw::default()))
        .get("usage")
        .cloned()
}

mod test_responses_run_helpers {
    use super::*;

    #[test]
    fn test_responses_from_run_uses_raw_response_fields_as_fallback() {
        let mut raw = Raw::new(json!({
            "raw_representation": {"response": {"status": "completed"}},
        }));
        raw.append(Raw::new(json!({
            "raw_representation": {"response": {
                "object": "response",
                "status": "failed",
                "metadata": {"source": "raw"},
                "error": {"code": "server_error", "message": "provider failed"},
                "usage": native(),
            }},
        })));
        let payload = payload(&AgentResponse {
            raw,
            ..answer(vec!["partial".into()])
        });
        assert_eq!(payload["status"], "failed");
        assert_eq!(payload["metadata"], json!({"source": "raw"}));
        let expected = json!({"code": "server_error", "message": "provider failed"});
        assert_eq!(payload["error"], expected);
        assert_eq!(payload["usage"]["total_tokens"], 9);
    }

    #[test]
    fn test_responses_from_run_prefers_valid_raw_usage_without_merging_af_counts() {
        let raw = Raw::new(json!({"object": "response", "usage": native()}));
        let payload = payload(&counted(&json!({"input_token_count": true}), raw));
        assert_eq!(payload["usage"], native());
    }

    #[test]
    fn test_responses_from_run_falls_back_to_complete_af_usage_when_raw_usage_is_invalid() {
        let raw = Raw::new(json!({"object": "response", "usage": {"input_tokens": 99}}));
        let counts = json!({
            "input_token_count": 5,
            "output_token_count": 3,
            "cache_read_input_token_count": 2,
            "cache_creation_input_token_count": 1,
            "reasoning_output_token_count": 1,
        });
        let payload = payload(&counted(&counts, raw));
        assert_eq!(payload["usage"]["input_tokens"], 5);
        assert_eq!(payload["usage"]["total_tokens"], 8);
    }

    #[test]
    fn test_responses_from_run_omits_invalid_raw_and_partial_af_usage() {
        let raw = Raw::new(json!({"object": "response", "usage": {"input_tokens": 99}}));
        let payload = payload(&counted(&json!({"input_token_count": 5}), raw));
        assert!(payload.get("usage").is_none());
    }

    #[test]
    fn test_responses_from_run_does_not_treat_lookalike_raw_usage_as_responses_usage() {
        let raw = Raw::new(json!({"usage": native()}));
        let payload = payload(&counted(&json!({"input_token_count": 5}), raw));
        assert!(payload.get("usage").is_none());
    }

    #[test]
    fn test_responses_from_run_maps_complete_usage_without_cross_filling() {
        let without_total = json!({
            "input_token_count": 5,
            "output_token_count": 3,
            "cache_read_input_token_count": 2,
            "cache_creation_input_token_count": 1,
            "reasoning_output_token_count": 1,
        });
        let expected = json!({
            "input_tokens": 5,
            "input_tokens_details": {"cached_tokens": 2, "cache_write_tokens": 1},
            "output_tokens": 3,
            "output_tokens_details": {"reasoning_tokens": 1},
            "total_tokens": 8,
        });
        assert_eq!(usage(&without_total), Some(expected));
        let zeros = json!({
            "input_token_count": 0,
            "output_token_count": 0,
            "total_token_count": 0,
            "cache_read_input_token_count": 0,
            "cache_creation_input_token_count": 0,
            "reasoning_output_token_count": 0,
        });
        let expected = json!({
            "input_tokens": 0,
            "input_tokens_details": {"cached_tokens": 0, "cache_write_tokens": 0},
            "output_tokens": 0,
            "output_tokens_details": {"reasoning_tokens": 0},
            "total_tokens": 0,
        });
        assert_eq!(usage(&zeros), Some(expected));
    }

    #[test]
    fn test_responses_from_run_omits_partial_usage() {
        for counts in [
            json!({"input_token_count": 2}),
            json!({"output_token_count": 3}),
            json!({"total_token_count": 5}),
            json!({
                "cache_read_input_token_count": 1,
                "cache_creation_input_token_count": 1,
                "reasoning_output_token_count": 1,
            }),
            json!({"input_token_count": 2, "output_token_count": 3}),
            json!({
                "output_token_count": 0,
                "cache_read_input_token_count": 0,
                "cache_creation_input_token_count": 0,
                "reasoning_output_token_count": 0,
            }),
            json!({
                "input_token_count": 0,
                "cache_read_input_token_count": 0,
                "cache_creation_input_token_count": 0,
                "reasoning_output_token_count": 0,
            }),
            json!({
                "input_token_count": 0,
                "output_token_count": 0,
                "cache_creation_input_token_count": 0,
                "reasoning_output_token_count": 0,
            }),
            json!({
                "input_token_count": 0,
                "output_token_count": 0,
                "cache_read_input_token_count": 0,
                "cache_creation_input_token_count": 0,
            }),
        ] {
            assert_eq!(usage(&counts), None, "{counts}");
        }
    }

    #[test]
    fn test_responses_from_run_uses_installed_sdk_usage_detail_schema() {
        // The newest form of the API has `cache_write_tokens`, so an answer that does not know it has no counts.
        let counts = json!({
            "input_token_count": 5,
            "output_token_count": 1,
            "cache_read_input_token_count": 1,
            "reasoning_output_token_count": 0,
        });
        assert_eq!(usage(&counts), None);
    }

    #[test]
    fn test_responses_from_run_omits_usage_that_cannot_map_consistently() {
        for [input, output, total, read, written, reasoning] in [
            [5, 1, 6, 100, 0, 0],
            [5, 1, 6, 3, 3, 0],
            [1, 1, 2, 0, 0, 2],
            [2, 3, 4, 0, 0, 0],
            [2, 3, 6, 0, 0, 0],
        ] {
            let counts = json!({
                "input_token_count": input,
                "output_token_count": output,
                "total_token_count": total,
                "cache_read_input_token_count": read,
                "cache_creation_input_token_count": written,
                "reasoning_output_token_count": reasoning,
            });
            assert_eq!(usage(&counts), None, "{counts}");
        }
    }

    #[test]
    fn test_responses_from_run_rejects_invalid_usage_count() {
        for key in [
            "input_token_count",
            "output_token_count",
            "total_token_count",
            "cache_read_input_token_count",
            "cache_creation_input_token_count",
            "reasoning_output_token_count",
        ] {
            for count in [json!(-1), json!(true), json!(1.5)] {
                let text = refused(&counted(&json!({key: count}), Raw::default()));
                assert!(text.contains("non-negative integer"), "{key}: {text}");
            }
        }
    }
}
