//! Messages from a caller: their name by content, and what comes back from the state after a restart.

use agent_framework_core::types::{Content, Message};
use agent_framework_durable::SessionState;
use agent_framework_durable::state::message_identity;
use agent_framework_testkit::{FakeClient, Reply, answer, say};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::history::{loaded, rows};
use crate::host::{Host, chat};
use crate::retention::{edit, old, push};
use crate::state::{empty, map, read, refused};
use crate::test_history_preparation::digest;

/// Two texts of one message that differ only in a detail of JSON.
fn revisions() -> [(Value, Value); 5] {
    [
        (json!({}), json!({"result": null})),
        (json!({"result": false}), json!({"result": 0})),
        (json!({"result": 0}), json!({"result": 0.0})),
        (json!({"result": 0.0}), json!({"result": -0.0})),
        (
            json!({"result": {"answer": false}}),
            json!({"result": {"answer": 0}}),
        ),
    ]
}

fn content(revision: &Value, is_nested: bool) -> Value {
    let mut content = json!({"type": "function_result", "call_id": "call"});
    let fields = content.as_object_mut().unwrap();
    fields.extend(map(revision.clone()));
    if is_nested {
        json!({"type": "function_result", "call_id": "outer", "items": [content]})
    } else {
        content
    }
}

fn message(content: &Value) -> Value {
    json!({"role": "tool", "message_id": "same", "contents": [content]})
}

fn hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest
        .iter()
        .fold(String::new(), |text, byte| text + &format!("{byte:02x}"))
}

#[test]
fn test_direct_message_metadata_keeps_every_json_value() {
    for value in ["null", "false", "0", "0.0", "\"\"", "[]", "{}"] {
        let value: Value = serde_json::from_str(value).unwrap();
        let mut raw = message(&json!({"type": "text", "text": "input"}));
        raw["additional_properties"] = json!({"provider_extra": value});
        let read: Message = serde_json::from_value(raw).unwrap();
        let written = &json!(read)["additional_properties"]["provider_extra"];
        assert_eq!(written.to_string(), value.to_string());
    }
}

/// The text behind the hash is written out here, because Python must get the same one.
#[test]
fn test_public_input_revisions_have_exact_contract_fingerprints() {
    for (first, second) in revisions() {
        for is_nested in [false, true] {
            let expected = |revision: &Value| {
                let result = revision.get("result");
                let result =
                    result.map_or_else(String::new, |value| format!(r#""result":{value},"#));
                let mut content = format!(
                    r#"{{"additional_properties":{{}},"call_id":"call",{result}"type":"function_result"}}"#
                );
                if is_nested {
                    content = format!(
                        r#"{{"additional_properties":{{}},"call_id":"outer","items":[{content}],"type":"function_result"}}"#
                    );
                }
                hash(&format!(
                    r#"{{"additional_properties":{{}},"contents":[{content}],"message_id":"same","role":"tool","type":"message"}}"#
                ))
            };
            for revision in [&first, &second] {
                let raw = message(&content(revision, is_nested));
                assert_eq!(digest(&raw), expected(revision), "{raw}");
            }
            assert_ne!(expected(&first), expected(&second));
        }
    }
}

#[tokio::test]
async fn test_public_agent_inputs_keep_revisions_through_json_cold_replay() {
    for (first, second) in revisions() {
        for is_nested in [false, true] {
            let client = FakeClient::new(["ack", "ack", "done"].map(say));
            let mut host = Host::new(chat(&client));
            for (turn, revision) in [&first, &second].into_iter().enumerate() {
                // Python sends the results without their calls. A service refuses that, so the model would not get them here.
                let call_id = if is_nested { "outer" } else { "call" };
                let call = json!({"type": "function_call", "call_id": call_id, "name": "work", "arguments": "{}"});
                let ask = json!({"role": "assistant", "message_id": format!("ask{turn}"), "contents": [call]});
                let request = json!({
                    "message": "", "correlationId": format!("c{turn}"),
                    "contextMessages": [ask, message(&content(revision, is_nested))],
                });
                host.run(request).await;
            }
            host.say("next", "c2").await;
            let requests = client.requests();
            let sent = requests[2].messages.visible();
            let results: Vec<_> = sent
                .filter_map(|message| message.contents[0].as_function_result())
                .map(|result| match result.items.as_deref() {
                    Some([inner]) if is_nested => inner.as_function_result().unwrap(),
                    _ => result,
                })
                .map(|result| result.result.clone().unwrap_or_default().to_string())
                .collect();
            let expected = [&first, &second].map(|revision| revision["result"].to_string());
            assert_eq!(results, expected);
        }
    }
}

/// What a tool gave is the same in the answer for the caller, in the conversation and in the next request.
#[tokio::test]
async fn test_hidden_public_fields_match_mailbox_transcript_and_cold_model_input() {
    let values = [
        json!(null),
        json!(false),
        json!(0),
        json!(0.0),
        json!(-0.0),
        json!({"answer": false}),
    ];
    for value in values {
        let result = json!({"type": "function_result", "call_id": "call", "result": value});
        for content in [
            result.clone(),
            json!({"type": "function_result", "call_id": "outer", "items": [result]}),
        ] {
            let content: Content = serde_json::from_value(content).unwrap();
            let mut output = answer(vec![content.clone()]);
            output.messages[0].message_id = Some("output".to_owned());
            output.messages[0].author_name = Some("tool-author".to_owned());
            let properties = &mut output.messages[0].additional_properties;
            properties.insert("public".to_owned(), false.into());
            let client = FakeClient::new([Reply::from(output), say("next answer").into()]);
            let mut host = Host::new(chat(&client));
            host.say("question", "c0").await;
            let delivered = host.state().result("c0").unwrap().unwrap();
            let delivered = delivered.response().unwrap().messages.remove(0);
            let saved = loaded(&host.state()).remove(1);
            for message in [&delivered, &saved] {
                assert_eq!(message.author_name.as_deref(), Some("tool-author"));
                assert_eq!(message.additional_properties["public"], false);
                assert_eq!(json!(message.contents), json!([content]));
            }
            host.say("next", "c1").await;
            let requests = client.requests();
            let mut sent = requests[1].messages.visible();
            // The program does not send a call without its result, or a result without its call.
            let again = sent.find(|one| one.message_id.as_deref() == Some("output"));
            if let Some(again) = again {
                assert_eq!(json!(again.contents), json!([content]));
            }
        }
    }
}

#[test]
fn test_input_extras_remain_inert_and_raw_sdk_fields_are_not_persisted() {
    let raw = json!({
        "role": "tool", "message_id": "same", "raw_representation": {"sdk": "message"},
        "futureMessage": {"type": "unregistered", "payload": [false, 0, 0.0]},
        "contents": [{
            "type": "function_result", "call_id": "outer", "result": null,
            "raw_representation": {"sdk": "content"},
            "futureContent": {"type": "unregistered", "payload": [null, false]},
            "items": [{
                "type": "function_result", "call_id": "inner", "result": {"answer": false},
                "raw_representation": {"sdk": "nested"}, "futureNested": {"value": 0.0},
            }],
        }],
    });
    let request = json!({"message": "", "correlationId": "c0", "contextMessages": [raw]});
    let request = agent_framework_durable::DurableRunRequest::from_json(request).unwrap();
    let mut state = SessionState::new();
    let new = state.new_messages(&request).unwrap();
    state.add_request(&request, &new, old()).unwrap();
    let wire = &rows(&state)[0];
    let extras = |place: &Value, name: &str| {
        let known = place.get(name).cloned();
        known.unwrap_or_else(|| place["pythonCoreFields"]["fields"][name].clone())
    };
    assert_eq!(extras(wire, "futureMessage"), raw["futureMessage"]);
    let content = &wire["contents"][0];
    assert_eq!(
        extras(content, "futureContent"),
        raw["contents"][0]["futureContent"]
    );
    let items = extras(content, "items");
    assert_eq!(extras(&items[0], "futureNested"), json!({"value": 0.0}));
    assert!(
        !state.json()["data"]
            .to_string()
            .contains("raw_representation")
    );
    let mut with_other_raw = raw.clone();
    with_other_raw["contents"][0]["raw_representation"] = json!(1);
    assert_eq!(digest(&raw), digest(&with_other_raw));
    let replayed = loaded(&state).remove(0);
    let outer = replayed.contents[0].as_function_result().unwrap();
    assert_eq!(outer.result.clone().unwrap_or_default(), Value::Null);
    let inner = outer.items.as_ref().unwrap()[0].as_function_result();
    assert_eq!(inner.unwrap().result, Some(json!({"answer": false})));
}

/// Fields that a content can have or not: the framework's names, the shared names, and some values.
fn optional_fields() -> Vec<(Value, Value, &'static str, &'static str, Vec<Value>)> {
    let call = json!({"type": "function_call", "call_id": "call", "name": "lookup"});
    let shared_call = json!({"$type": "functionCall", "callId": "call", "name": "lookup"});
    let result = json!({"type": "function_result", "call_id": "call"});
    let shared_result = json!({"$type": "functionResult", "callId": "call"});
    let error = || (json!({"type": "error"}), json!({"$type": "error"}));
    let row = |(core, shared), name, shared_name, values| (core, shared, name, shared_name, values);
    vec![
        row(
            (call, shared_call),
            "arguments",
            "arguments",
            vec![
                json!({}),
                json!(""),
                json!(" { \"partial\": "),
                json!({"answer": false}),
            ],
        ),
        row(
            error(),
            "message",
            "message",
            vec![json!(""), json!("diagnostic")],
        ),
        row(
            error(),
            "error_code",
            "errorCode",
            vec![json!(""), json!("tool_failed")],
        ),
        row(
            (result, shared_result),
            "result",
            "result",
            vec![json!(false), json!(0), json!({})],
        ),
        row(
            (
                json!({"type": "uri", "uri": "urn:asset"}),
                json!({"$type": "uri", "uri": "urn:asset"}),
            ),
            "media_type",
            "mediaType",
            vec![json!("image/png")],
        ),
        row(
            (
                json!({"type": "text_reasoning"}),
                json!({"$type": "reasoning"}),
            ),
            "text",
            "text",
            vec![json!(""), json!("reasoning")],
        ),
    ]
}

fn state_with(content: &Value) -> SessionState {
    let mut state = SessionState::new();
    let message = json!({"role": "tool", "messageId": "same", "contents": [content]});
    push(&mut state, "request", Some("c0"), old(), &[message]);
    state
}

#[test]
fn test_cold_optional_content_presence_survives_forward_shared_delivery_and_identity() {
    for (core, shared, name, shared_name, values) in optional_fields() {
        for value in values {
            let (mut core, mut shared) = (core.clone(), shared.clone());
            core[name] = value.clone();
            shared[shared_name] = value;
            let expected = digest(&message(&core));
            let mut state = state_with(&shared);
            for _ in 0..2 {
                let read = state
                    .entries()
                    .next()
                    .unwrap()
                    .messages()
                    .unwrap()
                    .remove(0);
                let identity = message_identity(&crate::history::plain(read)).unwrap();
                assert_eq!(identity, expected, "{core}");
                state = edit(&state, |_| {});
            }
        }
    }
}

#[test]
fn test_profile_cannot_supply_an_omitted_mapped_content_field() {
    for (_, mut shared, name, _, values) in optional_fields() {
        let profile = json!({
            "profile": "agent-framework-python.core-fields", "version": 1, "fields": {name: values[0]},
        });
        shared["pythonCoreFields"] = profile;
        let state = state_with(&shared);
        let error = agent_framework_durable::history::load(&state).unwrap_err();
        assert!(format!("{error:?}").contains("known"), "{error:?}");
        assert_eq!(rows(&state)[0]["contents"][0], shared);
    }
}

#[test]
fn test_presence_projection_does_not_relax_shared_nonnullable_fields() {
    for (kind, name, required) in [
        (
            "functionCall",
            "arguments",
            json!({"callId": "call", "name": "lookup"}),
        ),
        ("error", "message", json!({})),
        ("error", "errorCode", json!({})),
        ("data", "mediaType", json!({"uri": "urn:data"})),
        ("uri", "mediaType", json!({"uri": "urn:asset"})),
        ("reasoning", "text", json!({})),
    ] {
        let mut content = required;
        content["$type"] = kind.into();
        content[name] = Value::Null;
        let mut raw = empty("2.0.0");
        let messages = json!([{"role": "tool", "contents": [content]}]);
        raw["data"]["conversationHistory"] = json!([{"$type": "request", "messages": messages}]);
        let error = refused(&raw);
        assert!(error.contains("must be"), "{error}");
        raw["data"]["conversationHistory"][0]["messages"] = json!([]);
        read(&raw);
    }
}
