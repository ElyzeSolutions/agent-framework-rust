//! `ChatCompletion/ChatResponseUpdateExtensionsTests.cs`

use agent_framework_types::{
    ChatResponse, ChatResponseUpdate, Content, Message, Role, UsageDetails,
};

/// An update with a role, an id and an author. An empty role is no role.
fn update(role: &'static str, id: &str, author: &str, text: &str) -> ChatResponseUpdate {
    let some = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
    ChatResponseUpdate {
        role: some(role).map(|_| Role::from(role)),
        message_id: some(id),
        author_name: some(author),
        ..ChatResponseUpdate::text_part(text)
    }
}

fn join(updates: impl IntoIterator<Item = ChatResponseUpdate>) -> ChatResponse {
    ChatResponse::from_updates(updates).unwrap()
}

/// The role, the id, the author and the text of each message. A message has one text.
fn shape(response: &ChatResponse) -> Vec<[&str; 4]> {
    response.messages.iter().map(line).collect()
}

fn line(message: &Message) -> [&str; 4] {
    let [content] = message.contents.as_slice() else {
        panic!("one text in {message:?}");
    };
    [
        message.role.as_str(),
        message.message_id.as_deref().unwrap_or_default(),
        message.author_name.as_deref().unwrap_or_default(),
        content.as_text().unwrap(),
    ]
}

/// As in Python, the last date wins.
#[test]
fn to_chat_response_successfully_creates_response() {
    let usage = |input, output| {
        let usage = UsageDetails::new()
            .with(UsageDetails::INPUT, input)
            .with(UsageDetails::OUTPUT, output);
        ChatResponseUpdate::new(vec![Content::usage(usage)])
    };
    let mut first = update("assistant", "12345", "", "Hello");
    first.response_id = Some("someResponse".to_owned());
    first.created_at = Some("2024-02-03T04:05:06Z".to_owned());
    first.model = Some("model123".to_owned());
    let mut second = update("assistant", "", "Someone", ", ");
    second
        .additional_properties
        .get_or_insert_default()
        .insert("a".to_owned(), "b".into());
    let mut third = update("", "", "", "world!");
    third.created_at = Some("2025-02-03T04:05:06Z".to_owned());
    third.conversation_id = Some("123".to_owned());
    third
        .additional_properties
        .get_or_insert_default()
        .insert("c".to_owned(), "d".into());

    let response = join([first, second, third, usage(1, 2), usage(4, 5)]);
    let expected = ["assistant", "12345", "Someone", "Hello, world!"];
    assert_eq!(shape(&response), [expected]);
    let usage = response.usage_details.as_ref().unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(5));
    assert_eq!(usage.get(UsageDetails::OUTPUT), Some(7));
    assert_eq!(response.response_id.as_deref(), Some("someResponse"));
    assert_eq!(response.created_at.as_deref(), Some("2025-02-03T04:05:06Z"));
    assert_eq!(response.model.as_deref(), Some("model123"));
    assert_eq!(response.conversation_id.as_deref(), Some("123"));
    assert!(response.messages[0].additional_properties.is_empty());
    assert_eq!(response.additional_properties.len(), 2);
    assert_eq!(response.additional_properties["a"], "b");
    assert_eq!(response.additional_properties["c"], "d");
}

#[test]
fn to_chat_response_role_or_id_or_author_name_change_dictates_message_change() {
    let updates = [
        ("", "1", "!"),
        ("assistant", "1", "a"),
        ("assistant", "2", "b"),
        ("user", "2", "c"),
        ("user", "2", "d"),
        ("assistant", "3", "e"),
        ("tool", "4", "f"),
        ("tool", "4", "g"),
        ("tool", "5", "h"),
        ("human", "6", "i"),
        ("human", "7", "j"),
        ("human", "7", "k"),
        ("", "7", "l"),
        ("", "8", "m"),
    ];
    let response = join(updates.map(|(role, id, text)| update(role, id, "", text)));
    let expected = [
        ["assistant", "1", "", "!a"],
        ["assistant", "2", "", "b"],
        ["user", "2", "", "cd"],
        ["assistant", "3", "", "e"],
        ["tool", "4", "", "fg"],
        ["tool", "5", "", "h"],
        ["human", "6", "", "i"],
        ["human", "7", "", "jkl"],
        ["assistant", "8", "", "m"],
    ];
    assert_eq!(shape(&response), expected);
}

/// As in Python, an empty name replaces the name of the message.
#[test]
fn to_chat_response_author_name_change_dictates_message_boundary() {
    let mut updates: Vec<_> = [
        ("assistant", "Alice", "Hello "),
        ("", "Alice", "from "),
        ("", "", "Alice!"),
        ("", "Bob", "Hi "),
        ("", "Bob", "from "),
        ("", "", "Bob!"),
        ("assistant", "Charlie", "Greetings "),
        ("", "Charlie", "from Charlie!"),
        ("", "Alice", "Alice again!"),
        ("", "", " Still Alice."),
        ("", "", " And more."),
    ]
    .into_iter()
    .map(|(role, author, text)| update(role, "", author, text))
    .collect();
    let expected = [
        ["assistant", "", "Alice", "Hello from Alice!"],
        ["assistant", "", "Bob", "Hi from Bob!"],
        ["assistant", "", "Charlie", "Greetings from Charlie!"],
        [
            "assistant",
            "",
            "Alice",
            "Alice again! Still Alice. And more.",
        ],
    ];
    assert_eq!(shape(&join(updates.clone())), expected);
    updates[9].author_name = Some(String::new());
    let response = join(updates);
    assert_eq!(response.messages.len(), 4);
    assert_eq!(response.messages[3].author_name.as_deref(), Some(""));
}

#[test]
fn to_chat_response_author_name_with_other_boundaries() {
    let updates = [
        ("assistant", "1", "Alice", "A"),
        ("", "1", "Alice", "B"),
        ("", "1", "Bob", "C"),
        ("", "2", "Bob", "D"),
        ("", "2", "Bob", "E"),
        ("user", "2", "Bob", "F"),
        ("tool", "3", "Charlie", "G"),
        ("", "3", "Charlie", "H"),
    ];
    let updates = updates.map(|(role, id, author, text)| update(role, id, author, text));
    let expected = [
        ["assistant", "1", "Alice", "AB"],
        ["assistant", "1", "Bob", "C"],
        ["assistant", "2", "Bob", "DE"],
        ["user", "2", "Bob", "F"],
        ["tool", "3", "Charlie", "GH"],
    ];
    assert_eq!(shape(&join(updates)), expected);
}

/// As in Python, an empty name replaces the name of the message.
#[test]
fn to_chat_response_empty_or_null_author_name_does_not_create_boundary() {
    let empty = |text| ChatResponseUpdate {
        author_name: Some(String::new()),
        ..update("", "", "", text)
    };
    let response = join([
        update("assistant", "", "Assistant", "Hello"),
        empty(" world"),
        update("", "", "", "!"),
        empty(" How"),
        empty(" are"),
        update("", "", "", " you?"),
    ]);
    let expected = ["assistant", "", "", "Hello world! How are you?"];
    assert_eq!(shape(&response), [expected]);
}

#[test]
fn to_chat_response_message_id_null_to_non_null_does_not_create_boundary() {
    let response = join([
        update("assistant", "", "", "Hello"),
        update("", "", "", " there"),
        update("", "msg1", "", " from"),
        update("", "msg1", "", " AI"),
        update("", "msg2", "", "Next message"),
    ]);
    let expected = [
        ["assistant", "msg1", "", "Hello there from AI"],
        ["assistant", "msg2", "", "Next message"],
    ];
    assert_eq!(shape(&response), expected);
}

#[test]
fn to_chat_response_empty_message_id_does_not_create_boundary() {
    let empty = |text| ChatResponseUpdate {
        message_id: Some(String::new()),
        ..update("", "", "", text)
    };
    let response = join([
        update("assistant", "msg1", "", "Hello"),
        update("", "msg1", "", " world"),
        empty("!"),
        update("", "", "", " How"),
        empty(" are"),
        update("", "", "", " you?"),
    ]);
    let expected = ["assistant", "msg1", "", "Hello world! How are you?"];
    assert_eq!(shape(&response), [expected]);
}

#[test]
fn to_chat_response_role_null_to_non_null_does_not_create_boundary() {
    let response = join([
        update("", "1", "", "Hello"),
        update("", "1", "", " there"),
        update("assistant", "1", "", " from"),
        update("", "1", "", " AI"),
        update("user", "1", "", "User message"),
    ]);
    let expected = [
        ["assistant", "1", "", "Hello there from AI"],
        ["user", "1", "", "User message"],
    ];
    assert_eq!(shape(&response), expected);
}

#[test]
fn to_chat_response_custom_role_changes_create_boundary() {
    let response = join([
        update("agent1", "1", "", "Hello"),
        update("", "1", "", " from"),
        update("agent1", "1", "", " agent1"),
        update("agent2", "1", "", "Hi"),
        update("", "1", "", " from"),
        update("agent2", "1", "", " agent2"),
        update("assistant", "1", "", "Assistant here"),
    ]);
    let expected = [
        ["agent1", "1", "", "Hello from agent1"],
        ["agent2", "1", "", "Hi from agent2"],
        ["assistant", "1", "", "Assistant here"],
    ];
    assert_eq!(shape(&response), expected);
}

#[test]
fn to_chat_response_usage_content_extracted_from_contents() {
    let usage = UsageDetails::new().with(UsageDetails::TOTAL, 42);
    let response = join([
        update("", "", "", "Hello, "),
        update("", "", "", "world!"),
        ChatResponseUpdate::new(vec![Content::usage(usage.clone())]),
    ]);
    assert_eq!(shape(&response), [["assistant", "", "", "Hello, world!"]]);
    assert_eq!(response.usage_details, Some(usage));
}

/// Each content stays one of its own.
#[track_caller]
fn stay_apart(contents: &[Content]) {
    let updates = contents.iter().cloned();
    let response = join(updates.map(|content| ChatResponseUpdate::new(vec![content])));
    assert_eq!(response.messages.len(), 1);
    assert_eq!(response.messages[0].contents, contents);
}

#[test]
fn to_chat_response_image_generation_tool_result_content_with_distinct_call_ids_does_not_coalesce()
{
    let image = |id, bytes, media_type| {
        Content::image_generation_result(id, vec![Content::data(bytes, media_type)])
    };
    stay_apart(&[
        image("id-1", [1, 2, 3, 4], "image/png"),
        image("id-2", [5, 6, 7, 8], "image/jpeg"),
        image("id-3", [9, 10, 11, 12], "image/png"),
    ]);
}

#[test]
fn to_chat_response_web_search_tool_call_content_with_distinct_call_ids_does_not_coalesce() {
    let search = |id, query: &str| {
        Content::search_call(id, "web_search", format!(r#"{{"queries":["{query}"]}}"#))
    };
    stay_apart(&[
        search("ws1", "q1"),
        search("ws2", "q2"),
        search("ws3", "q3"),
    ]);
}

/// As in Python, two contents about one search stay two.
#[test]
fn to_chat_response_coalesces_web_search_tool_call_content_calling_to_chat_response_twice_on_same_updates()
 {
    let queries = r#"{"queries":["dotnet extensions"]}"#;
    let contents = vec![
        Content::text("Searching the web..."),
        Content::search_call("ws1", "web_search", "{}"),
        Content::search_call("ws1", "web_search", queries),
        Content::function_call("fc1", "SearchTool", r#"{"q":"te"#),
        Content::function_call("fc1", "", r#"st"}"#),
    ];
    let updates = contents
        .into_iter()
        .map(|part| ChatResponseUpdate::new(vec![part]));
    let updates: Vec<_> = updates.collect();
    let before = updates.clone();
    let first = join(updates.iter().cloned());
    let second = join(updates.iter().cloned());
    assert_eq!(first, second);
    assert_eq!(updates, before);
    let joined = &first.messages[0].contents;
    assert_eq!(joined.len(), 4);
    let call = joined[3].as_function_call().unwrap();
    assert_eq!(call.arguments_map()["q"], "test");
}
