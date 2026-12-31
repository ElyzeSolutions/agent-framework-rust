//! A streamed answer as events.

use agent_framework_core::types::{AgentResponseUpdate, Content, FunctionResult, MergeMode, Role};
use agent_framework_hosting_openai::responses::ResponseHead;
use serde_json::json;

use super::{
    all_text, deltas, events, events_of, general_error, last, named, piece, refusal, stream_of,
    types,
};

mod test_responses_run_helpers {
    use super::*;

    #[tokio::test]
    async fn test_responses_from_streaming_run() {
        let run = stream_of(vec![
            piece(None, vec![Content::text("hel")]),
            piece(None, vec![Content::text("lo")]),
        ]);
        let events = events_of(run, ResponseHead::new("resp_new", Some("conv_1"))).await;
        let first = events[0].to_sse();
        assert!(first.starts_with("event: response.created\ndata: {"));
        assert!(first.ends_with("}\n\n"));
        assert_eq!(
            events[0].data()["response"]["conversation"],
            json!({"id": "conv_1"})
        );
        let expected = [
            "response.created",
            "response.output_item.added",
            "response.content_part.added",
            "response.output_text.delta",
            "response.output_text.delta",
            "response.output_text.done",
            "response.content_part.done",
            "response.output_item.done",
            "response.completed",
        ];
        assert_eq!(types(&events), expected);
        assert_eq!(deltas(&events), ["hel", "lo"]);
        assert_eq!(last(&events)["conversation"], json!({"id": "conv_1"}));
        let done = &events[events.len() - 2].data()["item"];
        assert_eq!(done["id"], last(&events)["output"][0]["id"]);
        let numbers: Vec<_> = events
            .iter()
            .map(|event| event.data()["sequence_number"].as_u64().unwrap())
            .collect();
        assert_eq!(numbers, (0..9).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_omits_internal_function_exception() {
        let diagnostic = "test-token-value at /srv/private/tool.py";
        let parts = vec![Content::text("Error: Function failed.")];
        let result = FunctionResult {
            exception: Some(diagnostic.to_owned()),
            ..FunctionResult::new("call_1", parts)
        };
        let text = all_text(
            &events(stream_of(vec![AgentResponseUpdate {
                role: Some(Role::TOOL),
                contents: vec![result.into()],
                ..AgentResponseUpdate::default()
            }]))
            .await,
        );
        assert!(text.contains("Error: Function failed."));
        assert!(!text.contains(diagnostic));
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_preserves_marked_refusal_deltas() {
        let events = events(stream_of(vec![
            piece(None, vec![refusal("I cannot ")]),
            piece(None, vec![refusal("help.")]),
        ]))
        .await;
        let expected = [
            "response.created",
            "response.output_item.added",
            "response.content_part.added",
            "response.refusal.delta",
            "response.refusal.delta",
            "response.refusal.done",
            "response.content_part.done",
            "response.output_item.done",
            "response.completed",
        ];
        assert_eq!(types(&events), expected);
        let delta = events[3].data();
        assert!(delta["item_id"].as_str().is_some_and(|id| !id.is_empty()));
        assert_eq!(delta["output_index"], 0);
        assert_eq!(delta["content_index"], 0);
        assert_eq!(delta["sequence_number"], 3);
        let expected = json!([{"type": "refusal", "refusal": "I cannot help."}]);
        assert_eq!(last(&events)["output"][0]["content"], expected);
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_consumes_text_snapshot() {
        let events = events(stream_of(vec![
            piece(
                None,
                vec![Content::text("Hello ").with_merge_mode(MergeMode::Append)],
            ),
            piece(
                None,
                vec![Content::text("Hello world").with_merge_mode(MergeMode::Replace)],
            ),
        ]))
        .await;
        assert_eq!(deltas(&events), ["Hello ", "world"]);
        let done = named(&events, "response.output_text.done");
        assert_eq!(done[0]["text"], "Hello world");
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_rejects_divergent_or_shrinking_text_snapshot() {
        for other in ["Goodbye", "Hello"] {
            let events = events(stream_of(vec![
                piece(
                    None,
                    vec![Content::text("Hello world").with_merge_mode(MergeMode::Append)],
                ),
                piece(
                    None,
                    vec![Content::text(other).with_merge_mode(MergeMode::Replace)],
                ),
            ]))
            .await;
            assert_eq!(deltas(&events), ["Hello world"]);
            let done = named(&events, "response.output_text.done");
            assert_eq!(done[0]["text"], "Hello world");
            assert_eq!(events.last().unwrap().name(), "response.failed");
            assert_eq!(last(&events)["error"], general_error());
        }
    }

    #[tokio::test]
    async fn test_responses_from_streaming_run_preserves_mixed_text_and_refusal_parts() {
        let id = Some("msg_mixed");
        let events = events(stream_of(vec![
            piece(id, vec![Content::text("Partial answer.")]),
            piece(id, vec![refusal("I cannot continue.")]),
        ]))
        .await;
        let expected = [
            "response.created",
            "response.output_item.added",
            "response.content_part.added",
            "response.output_text.delta",
            "response.output_text.done",
            "response.content_part.done",
            "response.content_part.added",
            "response.refusal.delta",
            "response.refusal.done",
            "response.content_part.done",
            "response.output_item.done",
            "response.completed",
        ];
        assert_eq!(types(&events), expected);
        let parts = named(&events, "response.content_part.added");
        let places: Vec<_> = parts
            .iter()
            .map(|part| (&part["item_id"], &part["content_index"]))
            .collect();
        let id = json!("msg_mixed");
        assert_eq!(places, [(&id, &json!(0)), (&id, &json!(1))]);
        let expected = json!([
            {"type": "output_text", "text": "Partial answer.", "annotations": []},
            {"type": "refusal", "refusal": "I cannot continue."},
        ]);
        assert_eq!(last(&events)["output"][0]["content"], expected);
    }
}
