//! Rules for joining that no test of Microsoft shows.

use std::collections::BTreeSet;

use agent_framework_types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, Arguments, ChatResponse,
    ChatResponseUpdate, CodeInterpreterCall, Content, ErrorKind, FunctionCall, JsonMap, MergeMode,
    Message, ReasoningContent, Role, UsageDetails,
};
use serde_json::{Value, json};

fn joined(contents: Vec<Content>) -> Vec<Content> {
    let updates = contents
        .into_iter()
        .map(|content| ChatResponseUpdate::new(vec![content]));
    let mut response = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(response.messages.len(), 1);
    response.messages.remove(0).contents
}

fn map(value: &Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

fn call(id: Option<&str>, call_id: &str, arguments: &str) -> FunctionCall {
    FunctionCall {
        id: id.map(str::to_owned),
        ..FunctionCall::new(call_id, "f", arguments)
    }
}

fn reasoning(id: &str, text: Option<&str>, data: Option<&str>) -> Content {
    ReasoningContent {
        id: Some(id.to_owned()),
        text: text.map(str::to_owned),
        protected_data: data.map(str::to_owned),
        status: None,
    }
    .into()
}

fn in_part(content: Content, part: &str) -> Content {
    content.with_property("core", json!({"stream_part_id": part}))
}

#[test]
fn a_hosted_call_stays_hosted() {
    let first = FunctionCall {
        hosted: true,
        server_name: Some("s".to_owned()),
        ..call(None, "c", "{")
    };
    let contents = joined(vec![first.into(), call(None, "c", "}").into()]);
    let call = contents[0].as_function_call().unwrap();
    assert!(call.hosted);
    assert_eq!(call.server_name.as_deref(), Some("s"));
    assert_eq!(call.arguments, Some(Arguments::from("{}")));
}

#[test]
fn arguments_join_by_their_form() {
    let sum = |first: Arguments, later: Arguments, mode: Option<MergeMode>| {
        let mut first = Content::function_call("c", "first", first);
        let mut later = Content::function_call("c", "later", later);
        later.merge_mode = mode;
        first.join(later).map(|()| {
            let call = first.as_function_call().unwrap();
            (call.name.clone(), call.arguments.clone().unwrap())
        })
    };
    let first = || "first".to_owned();
    let object = |value: Value| Arguments::Map(map(&value));

    let both = sum(
        object(json!({"a": 1, "b": 1})),
        object(json!({"b": 2})),
        None,
    )
    .unwrap();
    assert_eq!(both, (first(), object(json!({"a": 1, "b": 2}))));
    let empty_text = sum("".into(), object(json!({"a": 1})), None).unwrap();
    assert_eq!(empty_text, (first(), object(json!({"a": 1}))));
    let empty_object = sum("x".into(), object(json!({})), None).unwrap();
    assert_eq!(empty_object, (first(), "x".into()));
    let both_forms = sum("x".into(), object(json!({"a": 1})), Some(MergeMode::Append));
    assert_eq!(both_forms.unwrap_err().kind(), ErrorKind::InvalidType);
    let snapshot = sum(
        "x".into(),
        object(json!({"a": 1})),
        Some(MergeMode::Replace),
    )
    .unwrap();
    assert_eq!(snapshot, ("later".to_owned(), object(json!({"a": 1}))));
    let snapshot = sum("x".into(), "y".into(), Some(MergeMode::Replace)).unwrap();
    assert_eq!(snapshot, ("later".to_owned(), "y".into()));
}

#[test]
fn text_and_object_arguments_of_one_call_are_an_error() {
    let object = Content::function_call("c", "f", map(&json!({"a": 1})));
    let updates = [Content::function_call("c", "f", "{"), object]
        .map(|content| ChatResponseUpdate::new(vec![content]));
    let error = ChatResponse::from_updates(updates).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidType);
}

#[test]
fn contents_that_do_not_join_say_why() {
    let kind = |mut first: Content, later: Content| first.join(later).unwrap_err().kind();
    let text = || Content::text("a");
    assert_eq!(
        kind(text(), Content::reasoning("a")),
        ErrorKind::InvalidType
    );
    assert_eq!(
        kind(Content::error("a"), Content::error("b")),
        ErrorKind::Content
    );
    let calls = kind(call(None, "a", "").into(), call(None, "b", "").into());
    assert_eq!(calls, ErrorKind::Content);
    let ids = kind(
        call(Some("1"), "a", "").into(),
        call(Some("2"), "a", "").into(),
    );
    assert_eq!(ids, ErrorKind::AdditionMismatch);
}

#[test]
fn a_chunk_without_an_id_finds_the_open_call_behind_a_call_with_an_id() {
    let contents = joined(vec![
        call(None, "c", "open ").into(),
        call(Some("1"), "c", "other ").into(),
        call(None, "c", "end").into(),
    ]);
    // The chunk with the id joined the first call and gave it the id. So the last chunk is a call of its own.
    assert_eq!(
        contents,
        [
            call(Some("1"), "c", "open other ").into(),
            call(None, "c", "end").into()
        ]
    );

    let named = |server: &str, chunk: FunctionCall| -> Content {
        FunctionCall {
            server_name: Some(server.to_owned()),
            ..chunk
        }
        .into()
    };
    let contents = joined(vec![
        named("a", call(None, "c", "open ")),
        named("b", call(Some("1"), "c", "other")),
        call(None, "c", "end").into(),
    ]);
    assert_eq!(
        contents,
        [
            named("a", call(None, "c", "open end")),
            named("b", call(Some("1"), "c", "other"))
        ]
    );
}

#[test]
fn calls_with_the_same_framework_id_join_over_messages() {
    let update = |role: Role, contents: Vec<Content>| AgentResponseUpdate {
        role: Some(role),
        ..AgentResponseUpdate::new(contents)
    };
    let response = AgentResponse::from_updates([
        update(
            Role::ASSISTANT,
            vec![call(Some("1"), "c", "{").into(), Content::text("x")],
        ),
        update(Role::TOOL, vec![call(Some("1"), "c", "}").into()]),
    ])
    .unwrap();
    // The second message has nothing left.
    let expected = vec![call(Some("1"), "c", "{}").into(), Content::text("x")];
    assert_eq!(response.messages, [Message::new(Role::ASSISTANT, expected)]);
}

#[test]
fn a_replacement_forgets_the_calls_before_it() {
    let mut joiner = AgentResponseJoiner::new();
    joiner
        .push(AgentResponseUpdate::new(vec![
            call(None, "c", "old").into(),
        ]))
        .unwrap();
    let replace = AgentResponseUpdate {
        merge_mode: Some(MergeMode::Replace),
        ..AgentResponseUpdate::new(vec![Content::text("x"), call(None, "c", "new").into()])
    };
    joiner.push(replace).unwrap();
    let response = joiner.finish().unwrap();
    assert_eq!(
        response.messages[0].contents,
        [Content::text("x"), call(None, "c", "new").into()]
    );
}

#[test]
fn an_answer_that_exists_goes_on() {
    let message = Message::new(
        Role::ASSISTANT,
        vec![call(None, "c", "{").into(), Content::text("x")],
    );
    let mut joiner = AgentResponseJoiner::from(AgentResponse::from(message));
    joiner
        .push(AgentResponseUpdate::new(vec![call(None, "c", "}").into()]))
        .unwrap();
    let response = joiner.finish().unwrap();
    assert_eq!(
        response.messages[0].contents,
        [call(None, "c", "{}").into(), Content::text("x")]
    );
}

#[test]
fn a_signature_goes_to_its_reasoning() {
    let part = |part: &str, text: &str| in_part(reasoning("r", Some(text), None), part);
    let signature = || reasoning("r", None, Some("sig"));
    // After the parts, it joins the last one. The item keeps two parts, and none is empty.
    let contents = joined(vec![part("a", "1"), part("b", "2"), signature()]);
    let expected = in_part(reasoning("r", Some("2"), Some("sig")), "b");
    assert_eq!(contents, [part("a", "1"), expected]);
    // Before the parts, it joins the first one.
    let contents = joined(vec![signature(), part("a", "1"), part("b", "2")]);
    let expected = in_part(reasoning("r", Some("1"), Some("sig")), "a");
    assert_eq!(contents, [expected, part("b", "2")]);
}

#[test]
fn signatures_of_two_reasonings_in_turns_go_to_their_parts() {
    let signature = |id: &str| reasoning(id, None, Some(&format!("signature-{id}")));
    let part = |id: &str, number: u8, text: &str| {
        in_part(reasoning(id, Some(text), None), &format!("{id}:{number}"))
    };
    let signed = |id: &str, text: &str| {
        let data = format!("signature-{id}");
        in_part(reasoning(id, Some(text), Some(&data)), &format!("{id}:0"))
    };
    let contents = joined(vec![
        signature("a"),
        signature("b"),
        // One more update of the first item.
        reasoning("a", None, None),
        part("b", 0, "second"),
        part("a", 0, "fir"),
        part("a", 0, "st"),
        part("a", 1, "third"),
    ]);
    // The place of an item is the one of its first update.
    assert_eq!(
        contents,
        [
            signed("a", "first"),
            signed("b", "second"),
            part("a", 1, "third")
        ]
    );
    // An item without a part keeps its own signature.
    let contents = joined(vec![signature("a"), signature("b"), part("b", 0, "second")]);
    assert_eq!(contents, [signature("a"), signed("b", "second")]);
}

#[test]
fn a_reasoning_between_two_texts_keeps_them_apart() {
    let stream = vec![
        Content::text("a"),
        Content::reasoning("b"),
        Content::text("c"),
    ];
    assert_eq!(joined(stream.clone()), stream);
}

#[test]
fn another_type_ends_the_parts_of_a_stream() {
    let part = |text: &str| in_part(Content::text(text), "a");
    let stream = vec![part("1"), Content::error("e"), part("2")];
    assert_eq!(joined(stream.clone()), stream);
}

#[test]
fn parts_of_a_code_interpreter_join_by_the_item_id_too() {
    let code = |text: &str, status: Option<&str>| -> Content {
        CodeInterpreterCall {
            call_id: None,
            inputs: Some(vec![Content::text(text)]),
            status: status.map(str::to_owned),
        }
        .into()
    };
    let named = |content: Content| content.with_property("openai", json!({"item_id": "i"}));
    let old = |content: Content| content.with_property("item_id", "i");
    let contents = joined(vec![
        named(code("a", Some("in_progress"))),
        Content::text("between"),
        old(code("b", Some("completed"))),
        code("without an id", None),
    ]);
    assert_eq!(
        contents,
        [
            old(named(code("ab", Some("completed")))),
            Content::text("between"),
            code("without an id", None),
        ]
    );
}

#[test]
fn the_answer_remembers_counts_that_were_not_measured() {
    let usage = |total: Option<i64>| {
        let counts = UsageDetails::new().with(UsageDetails::INPUT, 1);
        Content::usage(counts.with(UsageDetails::TOTAL, total))
    };
    let unmeasured = |contents: Vec<Content>| {
        let response = ChatResponse::from_updates([ChatResponseUpdate::new(contents)]).unwrap();
        (
            response.usage_details.unwrap().get(UsageDetails::TOTAL),
            response.unmeasured_usage_counts,
        )
    };
    let total = BTreeSet::from([UsageDetails::TOTAL.to_owned()]);
    assert_eq!(
        unmeasured(vec![usage(Some(2)), usage(None)]),
        (Some(2), total.clone())
    );
    assert_eq!(
        unmeasured(vec![usage(None), usage(Some(2))]),
        (Some(2), total)
    );
    // A name that is absent is not a count that nobody measured.
    let without = Content::usage(UsageDetails::new().with(UsageDetails::INPUT, 1));
    assert_eq!(
        unmeasured(vec![usage(Some(2)), without]),
        (Some(2), BTreeSet::new())
    );
    let snapshot = usage(Some(5)).with_merge_mode(MergeMode::Replace);
    assert_eq!(
        unmeasured(vec![usage(None), snapshot]),
        (Some(5), BTreeSet::new())
    );
}

#[test]
fn a_usage_value_that_is_not_a_count_survives_json() {
    let saved =
        json!({"input_token_count": 1, "total_token_count": null, "tier": "flex", "cost": 0.5});
    let usage: UsageDetails = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(serde_json::to_value(&usage).unwrap(), saved);
    assert!(!usage.contains("tier"));
    assert!(usage.contains(UsageDetails::TOTAL));
}

#[test]
fn a_finished_answer_does_not_change_again() {
    let response = ChatResponse::from_updates([
        ChatResponseUpdate::text_part("a"),
        ChatResponseUpdate::text_part("b"),
        ChatResponseUpdate::new(vec![
            Content::reasoning("c"),
            call(Some("1"), "c", "{}").into(),
        ]),
    ])
    .unwrap();
    assert_eq!(
        ChatResponse::from_updates(response.to_updates()).unwrap(),
        response
    );
}

#[test]
#[ignore = "finding 8"]
fn review_debug_hides_tool_exception() {
    let mut call = FunctionCall::new("c", "lookup", "{}");
    call.exception = Some("private-connection-string".into());
    let content = Content::from(call);
    assert!(!format!("{content:?}").contains("private-connection-string"));
}
