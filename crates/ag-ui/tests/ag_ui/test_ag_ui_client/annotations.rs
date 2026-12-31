//! Notes for a message that is not the last one.

use agent_framework_core::ChatStream;
use agent_framework_core::types::ChatResponseUpdate;
use agent_framework_testkit::tool;
use serde::Deserialize;

use super::*;

pub(super) fn notes(message_id: &str, annotations: &Value) -> Value {
    let value = json!({"messageId": message_id, "annotations": annotations});
    json!({"type": "CUSTOM", "name": "annotations", "value": value})
}

pub(super) fn event_value(answer: &Value) -> &Value {
    &answer["properties"]["ag_ui_custom_event"]["value"]
}

/// `_OmitRunMetadata`: hides the updates that are only about the run.
fn without_marks(stream: ChatStream) -> ChatStream {
    stream.map_updates(|update| {
        let properties = update.additional_properties.as_ref();
        let is_mark = properties.is_some_and(|properties| properties.contains_key("run_id"));
        if update.contents.is_empty() && is_mark {
            return ChatResponseUpdate::default();
        }
        update
    })
}

/// All texts of these updates together.
pub(super) fn all_text(updates: &Value) -> String {
    let texts = each(&of_type(&contents_in(updates), "text"), "text");
    items(&texts).map(text).collect()
}

mod test_agui_chat_client {
    use super::*;

    #[tokio::test]
    async fn test_public_response_attaches_annotations_to_the_referenced_message() {
        let annotations = json!([{
            "type": "citation",
            "url": "https://example.test/source",
            "annotated_regions": [{"type": "text_span", "start_index": 0, "end_index": 5}],
        }]);
        for is_late in [false, true] {
            let (first, second) = (said_as("m1", "First"), said_as("m2", "Second"));
            let event = notes("m1", &annotations);
            let (early, late) = if is_late {
                (None, Some(event))
            } else {
                (Some(event), None)
            };
            let events: Vec<_> = first
                .into_iter()
                .chain(early)
                .chain(second)
                .chain(late)
                .collect();
            let client = client(server(&in_events(&events)));
            for question in each_delivery(&asks(&client)) {
                for question in [question.clone(), question.change(without_marks)] {
                    for caller in CALLERS {
                        let (updates, answer) = question.ask(caller).await.unwrap();
                        assert_eq!(
                            all_text(&updates),
                            if is_filled(&updates) {
                                "FirstSecond"
                            } else {
                                ""
                            }
                        );
                        assert_eq!(
                            texts_by_id(&answer),
                            json!([["m1", "First"], ["m2", "Second"]])
                        );
                        let messages = &answer["messages"];
                        assert_eq!(messages[0]["contents"][0]["annotations"], annotations);
                        assert_eq!(messages[1]["contents"][0].get("annotations"), None);
                        assert_eq!(
                            *event_value(&answer),
                            json!({"messageId": "m1", "annotations": annotations})
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn test_public_annotations_preserve_a_completed_client_tool_round() {
        let annotations = json!([{"type": "citation", "url": "https://example.test/source"}]);
        let earlier = json!([{"type": "citation", "url": "https://example.test/earlier-source"}]);
        for planning_id in ["planning", "m1"] {
            for is_whole in [true, false] {
                let echo = tool("echo", &["value"], |arguments| text(&arguments["value"]));
                let mut plan = said_as(planning_id, "Checking").to_vec();
                plan.extend([
                    json!({"type": "TOOL_CALL_START", "toolCallId": "call-echo", "toolName": "echo"}),
                    json!({"type": "TOOL_CALL_ARGS", "toolCallId": "call-echo", "delta": r#"{"value":"done"}"#}),
                    json!({"type": "TOOL_CALL_END", "toolCallId": "call-echo"}),
                ]);
                if planning_id == "m1" {
                    plan.push(notes("m1", &earlier));
                }
                let mut end = said_as("m1", "First").to_vec();
                end.extend(said_as("m2", "Second"));
                end.push(notes("m1", &annotations));
                let transport = FakeTransport::new()
                    .reply(sends(&in_events(&plan)))
                    .reply(sends(&in_events(&end)));
                let mut options = in_thread("thread-1");
                options.tools = vec![echo.clone()];
                let mut question = asks(&client(transport.clone())).options(options);
                if is_whole {
                    question = question.whole();
                }

                let (_, answer) = question
                    .change(without_marks)
                    .ask(Caller::Agent)
                    .await
                    .unwrap();

                let requests = transport.bodies();
                assert_eq!(requests.len(), 2);
                assert!(
                    requests
                        .iter()
                        .all(|request| request["threadId"] == "thread-1")
                );
                assert_eq!(echo.call_count(), 1);
                let contents = contents_in(&answer["messages"]);
                let calls = of_type(&contents, "function_call");
                let results = of_type(&contents, "function_result");
                assert_eq!(each(&calls, "call_id"), json!(["call-echo"]));
                assert_eq!(each(&results, "call_id"), json!(["call-echo"]));
                let with_text: Vec<_> = items(&answer["messages"])
                    .filter(|message| is_filled(&of_type(&message["contents"], "text")))
                    .collect();
                let texts: Vec<_> = with_text
                    .iter()
                    .map(|message| (&message["message_id"], &message["contents"][0]["text"]))
                    .map(|(id, said)| (text(id), text(said)))
                    .collect();
                let texts: Vec<_> = texts.iter().map(|(id, said)| (&**id, &**said)).collect();
                assert_eq!(
                    texts,
                    [(planning_id, "Checking"), ("m1", "First"), ("m2", "Second")]
                );
                assert_eq!(with_text[1]["contents"][0]["annotations"], annotations);
                let planned = with_text[0]["contents"][0].get("annotations");
                assert_eq!(planned, (planning_id == "m1").then_some(&earlier));
                let history = &requests[1]["messages"];
                let results = items(history).filter(|message| message["role"] == "tool");
                let results: Vec<_> = results.collect();
                assert_eq!(results.len(), 1);
                assert_eq!(results[0]["toolCallId"], "call-echo");
                assert_eq!(results[0]["content"], "done");
            }
        }
    }

    #[tokio::test]
    async fn test_public_annotation_stream_preserves_structured_output() {
        #[derive(Deserialize)]
        struct Answer {
            reply: String,
        }
        let annotations = json!([{"type": "citation", "url": "https://example.test/source"}]);
        let mut events = said_as("m1", r#"{"reply":"First"}"#).to_vec();
        events.extend(said_as("m2", r#"{"reply":"Second"}"#));
        events.push(notes("m1", &annotations));
        let question = asks(&client(server(&events.into())));

        let response = in_time(question.stream().finish()).await.unwrap();
        assert_eq!(response.parse::<Answer>().unwrap().unwrap().reply, "Second");

        for caller in CALLERS {
            let (_, answer) = question.ask(caller).await.unwrap();
            assert_eq!(each(&answer["messages"], "message_id"), json!(["m1", "m2"]));
            assert_eq!(
                answer["messages"][0]["contents"][0]["annotations"],
                annotations
            );
        }
    }
}
