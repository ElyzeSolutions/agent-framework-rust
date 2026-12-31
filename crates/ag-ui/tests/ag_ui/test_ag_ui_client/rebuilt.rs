//! A middleware reads the whole answer, changes it and makes updates of it again.

use agent_framework_core::ChatStream;
use agent_framework_core::types::{ChatResponse, Content, MergeMode};

use super::annotations::{all_text, event_value, notes};
use super::*;

/// Holds the answer back and changes each text of the messages that `is_meant` takes.
fn rebuild(
    stream: ChatStream,
    replaces: bool,
    is_meant: impl Fn(&str) -> bool + Send + 'static,
    change: impl Fn(&mut Content) + Send + 'static,
) -> ChatStream {
    let changed = async move |mut answer: ChatResponse| {
        for message in &mut answer.messages {
            if is_meant(message.message_id.as_deref().unwrap_or_default()) {
                message.contents.iter_mut().for_each(&change);
            }
        }
        Ok(Some(answer))
    };
    stream.hold_and_change(changed, move |answer| {
        let mut updates = answer.to_updates();
        for update in &mut updates {
            update.merge_mode = replaces.then_some(MergeMode::Replace);
        }
        updates
    })
}

fn set_text(content: &mut Content, change: impl Fn(&str) -> String) {
    if let Some(body) = content.as_text_content_mut() {
        body.text = change(&body.text);
    }
}

mod test_agui_chat_client {
    use super::*;

    #[tokio::test]
    async fn test_buffered_final_message_redaction_preserves_previous_text_and_citations() {
        let annotations = json!([{"type": "citation", "url": "https://example.test/final-source"}]);
        let mut events = said_as("m1", "First").to_vec();
        events.extend(said_as("m2", "Second"));
        events.push(notes("m2", &annotations));
        let client = client(server(&in_events(&events)));
        for replaces in [false, true] {
            let question = asks(&client).change(move |stream| {
                rebuild(
                    stream,
                    replaces,
                    |id| id == "m2",
                    |content| {
                        set_text(content, |_| String::new());
                    },
                )
            });
            for caller in CALLERS {
                let (updates, answer) = question.ask(caller).await.unwrap();
                assert_eq!(texts_by_id(&answer), json!([["m1", "First"], ["m2", ""]]));
                let messages = &answer["messages"];
                assert_eq!(messages[0]["contents"][0].get("annotations"), None);
                assert_eq!(messages[1]["contents"][0]["annotations"], annotations);
                assert_eq!(
                    *event_value(&answer),
                    json!({"messageId": "m2", "annotations": annotations})
                );
                assert_eq!(all_text(&updates), "First");
            }
        }
    }

    #[tokio::test]
    async fn test_buffered_middleware_preserves_rebuilt_text_and_annotations() {
        for mode in ["uppercase", "redacted", "replacement"] {
            for message_count in [1, 2] {
                for batch_count in [1, 2] {
                    let note = |index| json!({"type": "citation", "url": format!("https://example.test/source-{index}")});
                    let annotations: Vec<_> = (0..batch_count).map(note).collect();
                    let mut events = said_as("m1", "First").to_vec();
                    if message_count == 2 {
                        events.extend(said_as("m2", "Second"));
                    }
                    events.extend(annotations.iter().map(|note| notes("m1", &json!([note]))));
                    let question = asks(&client(server(&events.into())));
                    let question = question.change(move |stream| {
                        rebuild(
                            stream,
                            mode == "replacement",
                            |_| true,
                            move |content| {
                                set_text(content, |text| {
                                    if mode == "uppercase" {
                                        text.to_uppercase()
                                    } else {
                                        String::new()
                                    }
                                });
                                if mode == "redacted" {
                                    let properties = &mut content.additional_properties;
                                    properties.insert("redacted".to_owned(), true.into());
                                }
                            },
                        )
                    });
                    let texts = if mode == "uppercase" {
                        ["FIRST", "SECOND"]
                    } else {
                        ["", ""]
                    };
                    let expected = json!([["m1", texts[0]], ["m2", texts[1]]]);
                    for caller in CALLERS {
                        let (updates, answer) = question.ask(caller).await.unwrap();
                        assert_eq!(texts_by_id(&answer), slice(&expected, ..message_count));
                        assert_eq!(all_text(&updates), texts[..message_count].concat());
                        let messages = &answer["messages"];
                        assert_eq!(
                            messages[0]["contents"][0]["annotations"],
                            json!(annotations)
                        );
                        if mode == "redacted" {
                            let contents = contents_in(messages);
                            assert!(items(&contents).all(|content| {
                                content["additional_properties"]["redacted"] == true
                            }));
                        }
                        assert_eq!(event_value(&answer)["messageId"], "m1");
                    }
                }
            }
        }
    }
}
