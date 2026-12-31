//! The places of the items in a stream.
//!
//! Python tells nothing about items that are no messages: the places of the messages have gaps. Here each item has its events, so the
//! tests look at the events of the messages and then at all places.

use agent_framework_core::types::{Annotation, Content, JsonMap};
use agent_framework_hosting_openai::responses::ResponseEvent;
use serde_json::{Value, json};

use super::{deltas, events, item_types, last, named, of_messages, piece, refusal, stream_of};

fn seattle() -> JsonMap {
    JsonMap::from_iter([("city".to_owned(), json!("Seattle"))])
}

fn places(events: &[&Value]) -> Vec<u64> {
    events
        .iter()
        .map(|event| event["output_index"].as_u64().unwrap())
        .collect()
}

/// Each item of the answer begins once and ends once, in its place, with the same id.
fn has_no_gaps(events: &[ResponseEvent]) {
    let output = last(events)["output"].as_array().unwrap();
    let mut added = places(&named(events, "response.output_item.added"));
    added.sort_unstable();
    assert_eq!(added, (0..output.len() as u64).collect::<Vec<_>>());
    let done = named(events, "response.output_item.done");
    assert_eq!(done.len(), output.len());
    for event in done {
        let place = event["output_index"].as_u64().unwrap();
        assert_eq!(event["item"], output[usize::try_from(place).unwrap()]);
    }
}

mod test_responses_run_helpers {
    use super::*;

    #[tokio::test]
    async fn test_streaming_message_reserves_preceding_function_call_index() {
        for (text, expected) in [
            (Content::text("Done."), "output_text"),
            (refusal("I cannot continue."), "refusal"),
        ] {
            let call = Content::function_call("call_1", "lookup", seattle());
            let events = events(stream_of(vec![piece(
                Some("msg_after_call"),
                vec![call, text],
            )]))
            .await;
            let output = &last(&events)["output"];
            assert_eq!(item_types(output), ["function_call", "message"]);
            let (added, done) = (
                of_messages(&events, "response.output_item.added"),
                of_messages(&events, "response.output_item.done"),
            );
            assert_eq!(places(&added), [1]);
            assert_eq!(places(&done), [1]);
            assert_eq!(done[0]["item"]["id"], output[1]["id"]);
            assert_eq!(output[1]["content"][0]["type"], expected);
            has_no_gaps(&events);
        }
    }

    #[tokio::test]
    async fn test_streaming_text_function_refusal_uses_final_output_indexes() {
        let id = Some("msg_mixed_output");
        let events = events(stream_of(vec![
            piece(id, vec![Content::text("Partial answer.")]),
            piece(
                id,
                vec![Content::function_call("call_1", "lookup", seattle())],
            ),
            piece(id, vec![refusal("I cannot continue.")]),
        ]))
        .await;
        let output = &last(&events)["output"];
        assert_eq!(item_types(output), ["message", "function_call", "message"]);
        assert_eq!(
            places(&of_messages(&events, "response.output_item.added")),
            [0, 2]
        );
        let done = of_messages(&events, "response.output_item.done");
        assert_eq!(places(&done), [0, 2]);
        assert_eq!(done[0]["item"]["id"], output[0]["id"]);
        assert_eq!(done[1]["item"]["id"], output[2]["id"]);
        assert_ne!(output[0]["id"], output[2]["id"]);
        assert_eq!(output[0]["content"][0]["type"], "output_text");
        assert_eq!(output[2]["content"][0]["type"], "refusal");
        has_no_gaps(&events);
    }

    #[tokio::test]
    async fn test_streaming_paired_mcp_output_reserves_one_index_before_refusal() {
        let events = events(stream_of(vec![piece(
            Some("msg_after_mcp"),
            vec![
                Content::mcp_call("mcp_1", "server", "lookup", seattle()),
                Content::mcp_result("mcp_1", "sunny"),
                refusal("I cannot continue."),
            ],
        )]))
        .await;
        let output = &last(&events)["output"];
        assert_eq!(item_types(output), ["mcp_call", "message"]);
        assert_eq!(output[0]["server_label"], "server");
        assert_eq!(output[0]["arguments"], r#"{"city": "Seattle"}"#);
        assert_eq!(output[0]["output"], "sunny");
        let added = of_messages(&events, "response.output_item.added");
        assert_eq!(places(&added), [1]);
        assert_eq!(added[0]["item"]["id"], output[1]["id"]);
        has_no_gaps(&events);
    }

    #[tokio::test]
    async fn test_streaming_output_index_projection_work_is_linear() {
        // Each piece gives the same number of events, however many came before it.
        let count = |rounds: usize| async move {
            let pieces = (0..rounds).flat_map(|round| {
                let id = format!("msg_{round}");
                let call =
                    Content::function_call(format!("call_{round}"), "lookup", JsonMap::new());
                [
                    piece(Some(&id), vec![call]),
                    piece(Some(&id), vec![Content::text("done")]),
                ]
            });
            let events = events(stream_of(pieces.collect())).await;
            has_no_gaps(&events);
            events.len() - 2
        };
        let one = count(1).await;
        assert_eq!(count(100).await, 100 * one);
    }

    #[tokio::test]
    async fn test_empty_text_annotation_does_not_split_streaming_message() {
        let id = Some("msg_annotations");
        let note = Annotation::citation()
            .with("title", "Source")
            .with("url", "https://example.com");
        let events = events(stream_of(vec![
            piece(id, vec![Content::text("Before")]),
            piece(id, vec![Content::text("").with_annotation(note)]),
            piece(id, vec![Content::text(" after")]),
        ]))
        .await;
        assert_eq!(named(&events, "response.output_item.added").len(), 1);
        assert_eq!(deltas(&events), ["Before", " after"]);
        let done = named(&events, "response.output_item.done");
        assert_eq!(places(&done), [0]);
        assert_eq!(done[0]["item"]["id"], last(&events)["output"][0]["id"]);
    }

    #[tokio::test]
    async fn test_empty_annotation_in_new_message_keeps_terminal_output_indexes() {
        let note = Annotation::citation()
            .with("title", "Source")
            .with("url", "https://example.com");
        let second = Some("msg_second");
        let events = events(stream_of(vec![
            piece(Some("msg_first"), vec![Content::text("First")]),
            piece(second, vec![Content::text("").with_annotation(note)]),
            piece(
                second,
                vec![Content::function_call("call_1", "lookup", JsonMap::new())],
            ),
            piece(second, vec![Content::text("Second")]),
        ]))
        .await;
        let output = &last(&events)["output"];
        assert_eq!(
            item_types(output),
            ["message", "message", "function_call", "message"]
        );
        assert_eq!(
            places(&of_messages(&events, "response.output_item.added")),
            [0, 1, 3]
        );
        let done = of_messages(&events, "response.output_item.done");
        assert_eq!(places(&done), [0, 1, 3]);
        for (event, place) in done.iter().zip([0, 1, 3]) {
            assert_eq!(event["item"]["id"], output[place]["id"]);
        }
        has_no_gaps(&events);
    }

    #[tokio::test]
    async fn test_repeated_code_interpreter_chunk_does_not_reserve_new_output_index() {
        let id = Some("msg_code");
        let code = |text: &str| Content::code_interpreter_call("ci_1", vec![Content::text(text)]);
        let events = events(stream_of(vec![
            piece(id, vec![code("print(")]),
            piece(id, vec![Content::text("Working.")]),
            piece(id, vec![code("'done')")]),
            piece(id, vec![Content::text(" Finished.")]),
        ]))
        .await;
        let output = &last(&events)["output"];
        assert_eq!(item_types(output), ["code_interpreter_call", "message"]);
        assert_eq!(
            places(&of_messages(&events, "response.output_item.added")),
            [1]
        );
        let done = of_messages(&events, "response.output_item.done");
        assert_eq!(places(&done), [1]);
        assert_eq!(done[0]["item"], output[1]);
        let parts = output[1]["content"].as_array().unwrap();
        let parts: Vec<_> = parts
            .iter()
            .map(|part| (&part["type"], &part["text"]))
            .collect();
        let kind = json!("output_text");
        let expected = [(&kind, &json!("Working.")), (&kind, &json!(" Finished."))];
        assert_eq!(parts, expected);
        assert_eq!(output[0]["code"], "print('done')");
        has_no_gaps(&events);
    }
}
