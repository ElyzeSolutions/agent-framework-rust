//! What the agent hears of the turns before.

use agent_framework_core::types::Message;
use agent_framework_testkit::ActingAgent;
use serde_json::{Value, json};

use super::{image, words, worked};
use crate::support::cites::assistant;
use crate::support::convert::assert_message;
use crate::support::{
    Caller, Reply, content, contents_of, host, input_of, says, stream, text, turns, types, user,
};

fn says_each(texts: &[&str]) -> ActingAgent {
    turns(
        texts
            .iter()
            .map(|it| vec![Message::assistant(*it)])
            .collect(),
    )
}

/// Sends a message with these parts after an answer.
async fn send_after(caller: &Caller, parts: Value, reply: &Reply, is_stream: bool) -> Reply {
    let body = json!({
        "model": "test-model", "input": [user(parts)], "stream": is_stream,
        "previous_response_id": reply.id(),
    });
    caller.send(body).await
}

fn uri(url: &str) -> Value {
    json!({"type": "uri", "uri": url})
}

#[tokio::test]
async fn test_multi_turn_text_then_text_with_image() {
    let agent = says_each(&["Send me an image", "Nice cat!"]);
    let caller = Caller::local(host(&agent));
    let first = caller.say("Hello", false).await;
    let url = "https://example.com/cat.jpg";
    let parts = json!([words("Here is my cat photo"), image(url)]);
    send_after(&caller, parts, &first, false).await.complete();
    let input = input_of(&agent, 1);
    let expected = json!([{"type": "text", "text": "Here is my cat photo"}, uri(url)]);
    assert_message(input.last().unwrap(), "user", &expected);
    let before = contents_of(&input[..input.len() - 1], "text");
    assert!(before.iter().any(|it| it["text"] == "Send me an image"));
}

#[tokio::test]
async fn test_multi_turn_text_and_image_then_text_and_file() {
    let agent = says_each(&["I see a landscape", "Document summarized"]);
    let caller = Caller::local(host(&agent));
    let photo = image("https://example.com/landscape.jpg");
    let first = [user(json!([words("What is in this photo?"), photo]))];
    let first = caller.send(json!({"input": first})).await;
    let url = "https://example.com/report.pdf";
    let file = json!({"type": "input_file", "file_url": url, "filename": "report.pdf"});
    let parts = json!([words("Now summarize this report"), file]);
    send_after(&caller, parts, &first, false).await.complete();
    let input = input_of(&agent, 1);
    let texts = contents_of(&input, "text");
    assert!(texts.iter().any(|it| it["text"] == "I see a landscape"));
    let expected = json!([{"type": "text", "text": "Now summarize this report"}, uri(url)]);
    assert_message(input.last().unwrap(), "user", &expected);
}

#[tokio::test]
async fn test_multi_turn_function_call_in_history() {
    let search = worked(
        "search",
        json!({"q": "cats"}),
        "found 10 cats",
        "I found 10 cats!",
    );
    let agent = turns(vec![
        search,
        vec![Message::assistant("Here are more details")],
    ]);
    let caller = Caller::local(host(&agent));
    let first = caller.say("Search for cats", false).await;
    let expected = ["function_call", "function_call_output", "message"];
    assert_eq!(types(&first.output()), expected);
    let second = caller.follow("Tell me more", false, &first).await;
    second.complete();
    let input = input_of(&agent, 1);
    let roles: Vec<_> = input
        .iter()
        .map(|it| it["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "assistant", "tool", "assistant", "user"]);
    assert_eq!(contents_of(&input, "function_call")[0]["name"], "search");
}

#[tokio::test]
async fn test_multi_turn_function_call_then_text_and_image() {
    let info = worked(
        "get_info",
        json!({"id": 1}),
        "info data",
        "Here is the info",
    );
    let agent = turns(vec![
        info,
        vec![Message::assistant("Image matches the data")],
    ]);
    let caller = Caller::local(host(&agent));
    let first = caller.say("Get info for item 1", false).await;
    let expected = ["function_call", "function_call_output", "message"];
    assert_eq!(types(&first.output()), expected);
    let url = "https://example.com/item1.jpg";
    let parts = json!([words("Does this image match?"), image(url)]);
    send_after(&caller, parts, &first, false).await.complete();
    let input = input_of(&agent, 1);
    assert_eq!(contents_of(&input, "function_call")[0]["name"], "get_info");
    assert_eq!(
        contents_of(&input, "function_result")[0]["result"],
        "info data"
    );
    let expected = json!([{"type": "text", "text": "Does this image match?"}, uri(url)]);
    assert_message(input.last().unwrap(), "user", &expected);
}

#[tokio::test]
async fn test_hosted_mcp_call_round_trip_does_not_orphan_function_call_output() {
    let id = "mcp_abc123";
    let call = content(json!({
        "type": "mcp_server_tool_call", "call_id": id, "tool_name": "search", "server_name": "api_specs",
        "arguments": "{\"q\": \"cats\"}",
    }));
    let result = content(json!({
        "type": "mcp_server_tool_result", "call_id": id, "output": [{"type": "text", "text": "found 10 cats"}],
    }));
    let search = vec![
        assistant(vec![call]),
        Message::tool(vec![result]),
        Message::assistant("I found 10 cats!"),
    ];
    let agent = turns(vec![
        search,
        vec![Message::assistant("Here are more details")],
    ]);
    let caller = Caller::local(host(&agent));
    let first = caller.say("Search for cats", false).await;
    assert_eq!(types(&first.output()), ["mcp_call", "message"]);
    let second = caller.follow("Tell me more", false, &first).await;
    second.complete();
    let input = input_of(&agent, 1);
    assert!(contents_of(&input, "function_result").is_empty());
    for kind in ["mcp_server_tool_call", "mcp_server_tool_result"] {
        let contents = contents_of(&input, kind);
        assert!(contents.iter().any(|it| it["call_id"] == id), "{kind}");
    }
}

#[tokio::test]
async fn test_multi_turn_reasoning_in_history() {
    let thought = content(json!({"type": "text_reasoning", "text": "Let me think about this..."}));
    let agent = turns(vec![
        vec![assistant(vec![thought, text("The answer is 42")])],
        vec![Message::assistant("Indeed, it is 42")],
    ]);
    let caller = Caller::local(host(&agent));
    let first = caller.say("What is the answer?", false).await;
    assert_eq!(types(&first.output()), ["reasoning", "message"]);
    let second = caller.follow("Are you sure?", false, &first).await;
    second.complete();
    let input = input_of(&agent, 1);
    let thoughts = contents_of(&input, "text_reasoning");
    assert_eq!(thoughts[0]["text"], "Let me think about this...");
}

#[tokio::test]
async fn test_multi_turn_with_mixed_content_and_streaming() {
    let agent =
        says("Send me an image").then(stream(vec![vec![text("I see ")], vec![text("a cat!")]]));
    let caller = Caller::local(host(&agent));
    let first = caller.say("Hello", false).await;
    let parts = json!([
        words("Describe this:"),
        image("https://example.com/cat.jpg")
    ]);
    let second = send_after(&caller, parts, &first, true).await;
    second.complete();
    let events = second.events();
    assert_eq!(events[0]["type"], "response.created");
    assert!(types(&events).contains(&"response.output_text.delta"));
    let done = second.events_of("response.output_text.done");
    assert_eq!(done.len(), 1);
    assert_eq!(done[0]["text"], "I see a cat!");
}

#[tokio::test]
async fn test_three_turn_conversation_with_mixed_content() {
    let analyze = worked(
        "analyze",
        json!({"mode": "deep"}),
        "analysis complete",
        "Analysis done!",
    );
    let agent = turns(vec![
        vec![Message::assistant("Hello! How can I help?")],
        analyze,
        vec![Message::assistant("The image shows a chart")],
    ]);
    let caller = Caller::local(host(&agent));
    let first = caller.say("Hi", false).await;
    let second = caller.follow("Analyze something", false, &first).await;
    let url = "https://example.com/chart.png";
    let parts = json!([words("What about this image?"), image(url)]);
    send_after(&caller, parts, &second, false).await.complete();
    let input = input_of(&agent, 2);
    assert_eq!(input.len(), 7);
    let last = std::slice::from_ref(input.last().unwrap());
    let images = contents_of(last, "uri");
    assert_eq!(images.len(), 1);
    assert_eq!(images[0]["uri"], url);
    assert_eq!(contents_of(&input, "function_call")[0]["name"], "analyze");
}
