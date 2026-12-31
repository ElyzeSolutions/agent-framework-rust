use std::collections::BTreeSet;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Role};
use agent_framework_core::{Tool, ToolChoice, ToolRunner};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::responses::{ResponsesServer, ResponsesSettings};
use agent_framework_testkit::{Act, FakeClient, ScriptedAgent, agent_update, answer, say, tool};
use serde_json::{Value, json};

use crate::server::{hosting, id, kinds, of, saying, site_of, streamed, text, with_conversations};
use crate::site::Site;

const TEXTS: [&str; 5] = [
    "Hello",
    "",
    "Hello! How are you? I'm fine. 100% \"great\" \\ <tag> & 'more'; ünï – 😀",
    "Line 1\nLine 2\r\n\nLine 3\n",
    "...!!!???,;:",
];

/// Gives the text word by word, with the white space.
fn in_pieces(text: &str) -> ScriptedAgent {
    ScriptedAgent::streaming(&text.split_inclusive(' ').collect::<Vec<_>>())
}

async fn check_whole(expected: &str) {
    let answer = saying(expected).respond(json!({"input": "Hi"})).await;
    assert_eq!(answer["status"], "completed");
    assert_eq!(text(&answer), expected);
}

async fn check_streamed(expected: &str) {
    let events = hosting(in_pieces(expected))
        .stream(json!({"input": "Hi"}))
        .await;
    assert_eq!(kinds(&events)[0], "response.created");
    let last = events.last().unwrap();
    assert_eq!(last["type"], "response.completed");
    assert_eq!(streamed(&events), expected);
    assert_eq!(text(&last["response"]), expected);
}

#[tokio::test]
async fn create_response_streaming_with_simple_message_returns_streaming_updates_async() {
    check_streamed("One two three").await;
}

#[tokio::test]
async fn create_response_with_simple_message_returns_complete_response_async() {
    check_whole("Hello! How can I help you today?").await;
}

#[tokio::test]
async fn create_response_streaming_with_multiple_chunks_streams_all_content_async() {
    let expected = "This is a test response with multiple words";
    let events = hosting(in_pieces(expected))
        .stream(json!({"input": "Hi"}))
        .await;
    assert_eq!(streamed(&events), expected);
    assert_eq!(of(&events, "response.output_text.delta").len(), 8);
}

#[tokio::test]
async fn create_response_with_multiple_agents_each_agent_responds_correctly_async() {
    for expected in ["Response from the first", "Response from the second"] {
        check_whole(expected).await;
    }
}

#[tokio::test]
async fn create_response_same_agent_streaming_and_non_streaming_both_work_correctly_async() {
    let site = saying("The same words");
    let answer = site.respond(json!({"input": "Hi"})).await;
    let events = site.stream(json!({"input": "Hi"})).await;
    assert_eq!(text(&answer), "The same words");
    assert_eq!(streamed(&events), "The same words");
}

#[tokio::test]
async fn create_response_completed_response_has_correct_status_async() {
    check_whole("Complete").await;
}

#[tokio::test]
async fn create_response_streaming_verify_event_sequence_contains_expected_events_async() {
    let events = hosting(in_pieces("A b"))
        .stream(json!({"input": "Hi"}))
        .await;
    let expected = [
        "response.created",
        "response.in_progress",
        "response.output_item.added",
        "response.content_part.added",
        "response.output_text.delta",
        "response.output_text.delta",
        "response.output_text.done",
        "response.content_part.done",
        "response.output_item.done",
        "response.completed",
    ];
    assert_eq!(kinds(&events), expected);
}

#[tokio::test]
async fn create_response_streaming_empty_response_handles_gracefully_async() {
    check_streamed("").await;
}

#[tokio::test]
async fn create_response_includes_metadata_has_required_fields_async() {
    let answer = saying("Ok")
        .respond(json!({"input": "Hi", "model": "m"}))
        .await;
    assert!(answer["created_at"].as_u64().unwrap() > 1_700_000_000);
    assert_eq!(answer["status"], "completed");
    assert_eq!(answer["model"], "m");
}

#[tokio::test]
async fn create_response_streaming_long_text_streams_all_content_async() {
    let words: Vec<_> = (0..1000).map(|at| format!("word{at}")).collect();
    check_streamed(&words.join(" ")).await;
}

#[tokio::test]
async fn create_response_streaming_output_indices_are_consistent_async() {
    let events = hosting(in_pieces("A b c"))
        .stream(json!({"input": "Hi"}))
        .await;
    let places: Vec<_> = events
        .iter()
        .filter_map(|event| event.get("output_index"))
        .collect();
    assert!(places.len() > 5);
    assert!(places.iter().all(|place| **place == 0));
}

#[tokio::test]
async fn create_response_streaming_single_word_streams_correctly_async() {
    check_streamed("Hello").await;
}

#[tokio::test]
async fn create_response_streaming_special_characters_preserves_formatting_async() {
    for text in TEXTS {
        check_streamed(text).await;
    }
}

#[tokio::test]
async fn create_response_special_characters_preserves_content_async() {
    for text in TEXTS {
        check_whole(text).await;
    }
}

#[tokio::test]
async fn create_response_streaming_item_ids_are_consistent_async() {
    let events = hosting(in_pieces("A b c"))
        .stream(json!({"input": "Hi"}))
        .await;
    let ids = events.iter().filter_map(|event| event.get("item_id"));
    let items = events
        .iter()
        .filter_map(|event| event.get("item")?.get("id"));
    let ids: BTreeSet<_> = ids.chain(items).map(|id| id.as_str().unwrap()).collect();
    assert_eq!(ids.len(), 1);
}

#[tokio::test]
async fn create_response_multiple_sequential_requests_all_succeed_async() {
    let site = saying("Ok");
    for _ in 0..5 {
        let answer = site.respond(json!({"input": "Hi"})).await;
        assert_eq!(
            (text(&answer).as_str(), &answer["status"]),
            ("Ok", &json!("completed"))
        );
    }
}

#[tokio::test]
async fn create_response_streaming_multiple_sequential_requests_all_stream_correctly_async() {
    let site = hosting(in_pieces("One two"));
    for _ in 0..3 {
        assert_eq!(
            streamed(&site.stream(json!({"input": "Hi"})).await),
            "One two"
        );
    }
}

#[tokio::test]
async fn create_response_multiple_requests_generate_unique_ids_async() {
    let site = saying("Ok");
    let mut ids = BTreeSet::new();
    for _ in 0..10 {
        ids.insert(id(&site.respond(json!({"input": "Hi"})).await));
    }
    assert_eq!(ids.len(), 10);
}

#[tokio::test]
async fn create_response_streaming_sequence_numbers_are_monotonically_increasing_async() {
    let events = hosting(in_pieces("A b c d"))
        .stream(json!({"input": "Hi"}))
        .await;
    for (number, event) in events.iter().enumerate() {
        assert_eq!(event["sequence_number"], number);
    }
}

#[tokio::test]
async fn create_response_model_information_is_correct_async() {
    let answer = saying("Ok").respond(json!({"input": "Hi"})).await;
    // Without a model in the request the answer has the name of the agent.
    assert_eq!(answer["model"], "Test Agent");
}

#[tokio::test]
async fn create_response_streaming_punctuation_preserves_content_async() {
    check_streamed("Wait... what?! Yes; no: \"maybe\" (or not) - done.").await;
}

#[tokio::test]
async fn create_response_short_input_returns_valid_response_async() {
    let answer = saying("Ok").respond(json!({"input": "?"})).await;
    assert_eq!(text(&answer), "Ok");
}

#[tokio::test]
async fn create_response_streaming_content_indices_are_consistent_async() {
    let events = hosting(in_pieces("A b c"))
        .stream(json!({"input": "Hi"}))
        .await;
    let places: Vec<_> = events
        .iter()
        .filter_map(|event| event.get("content_index"))
        .collect();
    assert!(places.len() > 3);
    assert!(places.iter().all(|place| **place == 0));
}

#[tokio::test]
async fn create_response_newlines_preserves_formatting_async() {
    check_whole("Line 1\nLine 2\n\nLine 3").await;
}

#[tokio::test]
async fn create_response_streaming_newlines_preserves_formatting_async() {
    check_streamed("Line 1\nLine 2\n\nLine 3").await;
}

/// The parts of the one message with these contents, whole and streamed.
async fn parts(contents: Vec<Content>) -> (Value, Value) {
    let agent = || ScriptedAgent::new(Act::Stream(vec![agent_update(Some("m"), contents.clone())]));
    let whole = hosting(agent()).respond(json!({"input": "Hi"})).await;
    assert_eq!(whole["status"], "completed");
    let events = hosting(agent()).stream(json!({"input": "Hi"})).await;
    let last = events.last().unwrap();
    assert_eq!(last["type"], "response.completed");
    (whole["output"].clone(), last["response"]["output"].clone())
}

const PICTURE: &str = "https://example.com/image.png";
const SOUND: &str = "data:audio/mpeg;base64,AQID";

#[tokio::test]
async fn create_response_image_content_returns_correctly_async() {
    let (whole, _) = parts(vec![Content::uri(PICTURE, Some("image/png")).unwrap()]).await;
    assert_eq!(whole[0]["content"][0]["image_url"], PICTURE);
}

#[tokio::test]
async fn create_response_streaming_image_content_streams_correctly_async() {
    let (_, streamed) = parts(vec![Content::uri(PICTURE, Some("image/png")).unwrap()]).await;
    assert_eq!(streamed[0]["content"][0]["image_url"], PICTURE);
}

#[tokio::test]
async fn create_response_audio_content_returns_correctly_async() {
    let (whole, _) = parts(vec![Content::uri(SOUND, None).unwrap()]).await;
    let sound = json!({"data": "AQID", "format": "mp3"});
    assert_eq!(whole[0]["content"][0]["input_audio"], sound);
}

#[tokio::test]
async fn create_response_streaming_audio_content_streams_correctly_async() {
    let (_, streamed) = parts(vec![Content::uri(SOUND, None).unwrap()]).await;
    assert_eq!(streamed[0]["content"][0]["type"], "input_audio");
}

#[tokio::test]
async fn create_response_function_call_returns_correctly_async() {
    let call = Content::function_call("call-1", "get_weather", "{\"location\":\"Seattle\"}");
    let (whole, _) = parts(vec![call]).await;
    assert_eq!(whole[0]["type"], "function_call");
    assert_eq!(whole[0]["name"], "get_weather");
    assert_eq!(whole[0]["arguments"], "{\"location\":\"Seattle\"}");
    assert_eq!(whole[0]["call_id"], "call-1");
}

/// A server that lets the functions of the caller through.
fn with_client_functions(client: &FakeClient, tools: Vec<Tool>) -> Site {
    let agent = ChatAgent::builder(client.clone())
        .tools(tools)
        .build()
        .unwrap();
    let settings = ResponsesSettings {
        allowed: AllowedOptions::generation_and(["function_tools"]).refuse_others(),
        ..ResponsesSettings::default()
    };
    site_of(&ResponsesServer::new(AgentState::new(agent)).settings(settings))
}

fn asks(name: &str, arguments: &str) -> FakeClient {
    let call = Content::function_call("call-1", name, arguments);
    FakeClient::new([answer(vec![call])]).then(say("It is sunny."))
}

#[tokio::test]
async fn create_response_with_allowed_client_function_tool_forwards_tool_and_returns_function_call_async()
 {
    let client = asks("get_weather", "{\"location\":\"Valencia, Spain\"}");
    let body = json!({"input": "What is the weather?", "tools": [{
        "type": "function",
        "name": "get_weather",
        "description": "Retrieves current weather.",
        "parameters": {"type": "object", "properties": {"units": {"type": "string"}}},
        "strict": true,
    }]});
    let answer = with_client_functions(&client, Vec::new())
        .respond(body)
        .await;

    let options = &client.requests()[0].options;
    assert_eq!(options.allow_multiple_tool_calls, None);
    assert!(
        options
            .tool_choice
            .as_ref()
            .is_none_or(|choice| *choice == ToolChoice::AUTO)
    );
    let [tool] = options.tools.as_slice() else {
        panic!("{:?}", options.tools)
    };
    assert_eq!(tool.name(), "get_weather");
    assert_eq!(tool.spec().description, "Retrieves current weather.");
    assert!(tool.spec().parameters["properties"].get("units").is_some());
    assert!(matches!(tool.runner(), ToolRunner::Host));
    assert_eq!(answer["output"].as_array().unwrap().len(), 1);
    assert_eq!(answer["output"][0]["type"], "function_call");
    assert_eq!(answer["output"][0]["name"], "get_weather");
}

#[tokio::test]
async fn create_response_with_hosted_ai_function_forwards_and_executes_tool_async() {
    let client = asks("get_weather", "{\"city\":\"Valencia\"}");
    let weather = tool("get_weather", &["city"], |values| {
        format!("Sunny in {}", values["city"].as_str().unwrap())
    });
    let agent = ChatAgent::builder(client.clone()).tools(weather.clone());
    let answer = hosting(agent.build().unwrap())
        .respond(json!({"input": "Hi"}))
        .await;

    assert_eq!(weather.call_count(), 1);
    assert_eq!(client.calls(), 2);
    assert_eq!(text(&answer), "It is sunny.");
    let output = answer["output"].as_array().unwrap();
    assert!(
        output
            .iter()
            .any(|item| item["output"][0]["text"] == "Sunny in Valencia"),
        "{output:?}"
    );
}

fn documents() -> Tool {
    let json =
        json!({"type": "mcp", "server_label": "mcp", "server_url": "https://example.test/mcp"});
    Tool::service(json.as_object().unwrap().clone())
}

fn is_documents(tool: &Tool) -> bool {
    let ToolRunner::Service(json) = tool.runner() else {
        return false;
    };
    json["server_url"] == "https://example.test/mcp"
}

#[tokio::test]
async fn create_response_with_hosted_mcp_tool_forwards_tool_to_responses_provider_async() {
    let client = FakeClient::new([say("Found")]);
    let site = with_client_functions(&client, vec![documents()]);
    site.respond(json!({"input": "Search the documentation."}))
        .await;
    let tools = &client.requests()[0].options.tools;
    assert!(tools.len() == 1 && is_documents(&tools[0]));
}

#[tokio::test]
async fn create_response_with_client_function_named_mcp_does_not_replace_hosted_mcp_tool_async() {
    let client = FakeClient::new([say("Found")]);
    let site = with_client_functions(&client, vec![documents()]);
    let tools = json!([{"type": "function", "name": "mcp"}]);
    site.respond(json!({"input": "Search", "tools": tools}))
        .await;
    let tools = &client.requests()[0].options.tools;
    assert_eq!(tools.len(), 2);
    assert!(tools.iter().any(is_documents));
    assert!(tools.iter().any(|tool| tool.name() == "mcp"));
}

/// .NET sends both tools and gives the call to the caller. In Rust a function of the caller can never stand in for one of the agent.
#[tokio::test]
async fn create_response_with_conflicting_client_function_forwards_both_tools_to_chat_client_async()
{
    let client = asks("get_weather", "{}");
    let own = tool("get_weather", &[], |_| "hosted".to_owned());
    let site = with_client_functions(&client, vec![own.clone()]);
    let tools =
        json!([{"type": "function", "name": "get_weather", "description": "Of the caller"}]);
    let answer = site
        .post("/responses", &json!({"input": "Hi", "tools": tools}))
        .await;

    assert_eq!(own.call_count(), 0);
    assert_eq!(client.calls(), 0);
    assert!(answer.status >= 400, "{answer:?}");
}

#[tokio::test]
async fn create_response_streaming_function_call_streams_correctly_async() {
    let call = Content::function_call("call-1", "calculate", "{\"expression\":\"2+2\"}");
    let agent = ScriptedAgent::new(Act::Stream(vec![agent_update(Some("m"), vec![call])]));
    let events = hosting(agent).stream(json!({"input": "Hi"})).await;
    let done = of(&events, "response.function_call_arguments.done");
    assert_eq!(done[0]["arguments"], "{\"expression\":\"2+2\"}");
    assert_eq!(kinds(&events)[0], "response.created");
}

fn mixed() -> Vec<Content> {
    let picture = Content::uri(PICTURE, Some("image/png")).unwrap();
    vec![Content::text("Here: "), picture, Content::text(" and more")]
}

#[tokio::test]
async fn create_response_mixed_content_returns_correctly_async() {
    let (whole, streamed) = parts(mixed()).await;
    let count = |output: &Value| {
        let items = output.as_array().unwrap().iter();
        items
            .map(|item| item["content"].as_array().unwrap().len())
            .sum::<usize>()
    };
    assert_eq!(count(&whole), 3);
    assert_eq!(count(&streamed), 3);
}

#[tokio::test]
async fn create_response_streaming_mixed_content_streams_correctly_async() {
    let agent = ScriptedAgent::new(Act::Stream(vec![agent_update(Some("m"), mixed())]));
    let events = hosting(agent).stream(json!({"input": "Hi"})).await;
    assert_eq!(kinds(&events)[2], "response.output_item.added");
    assert_eq!(events.last().unwrap()["type"], "response.completed");
}

#[tokio::test]
async fn create_response_streaming_text_done_includes_done_event_async() {
    let events = hosting(in_pieces("One two"))
        .stream(json!({"input": "Hi"}))
        .await;
    assert_eq!(
        of(&events, "response.output_text.done")[0]["text"],
        "One two"
    );
}

#[tokio::test]
async fn create_response_streaming_content_part_added_includes_event_async() {
    let events = hosting(in_pieces("One two"))
        .stream(json!({"input": "Hi"}))
        .await;
    let part = &of(&events, "response.content_part.added")[0]["part"];
    assert_eq!(
        (&part["type"], &part["text"]),
        (&json!("output_text"), &json!(""))
    );
}

fn chat(client: &FakeClient) -> Site {
    with_conversations(ChatAgent::builder(client.clone()).build().unwrap())
}

#[tokio::test]
async fn create_response_with_conversation_id_does_not_forward_conversation_id_to_i_chat_client_async()
 {
    let client = FakeClient::new([say("Ok")]);
    let site = chat(&client);
    let conversation = site.new_conversation().await;
    let answer = site
        .respond(json!({"input": "Hi", "conversation": conversation}))
        .await;
    assert_eq!(answer["conversation"]["id"], conversation);
    assert_eq!(client.requests()[0].options.conversation_id, None);
}

#[tokio::test]
async fn create_response_streaming_with_conversation_id_does_not_forward_conversation_id_to_i_chat_client_async()
 {
    let client = FakeClient::new([say("Ok")]);
    let site = chat(&client);
    let conversation = site.new_conversation().await;
    let events = site
        .stream(json!({"input": "Hi", "conversation": conversation}))
        .await;
    assert_eq!(events.last().unwrap()["type"], "response.completed");
    assert_eq!(client.requests()[0].options.conversation_id, None);
}

#[tokio::test]
async fn create_response_with_conversation_second_request_includes_prior_messages_async() {
    let client = FakeClient::new([say("Hello Ana")]);
    let site = chat(&client);
    let conversation = site.new_conversation().await;
    for input in ["My name is Ana", "What is my name?"] {
        site.respond(json!({"input": input, "conversation": conversation}))
            .await;
    }

    let requests = client.requests();
    let roles = |at: usize| -> Vec<Role> {
        let messages = requests[at].messages.visible();
        messages.map(|message| message.role.clone()).collect()
    };
    assert_eq!(roles(0), [Role::USER]);
    assert_eq!(roles(1), [Role::USER, Role::ASSISTANT, Role::USER]);
}

#[tokio::test]
async fn create_response_with_nonexistent_conversation_returns_not_found_async() {
    let site = chat(&FakeClient::default());
    for stream in [false, true] {
        let body = json!({"input": "Hi", "conversation": "conv_nothing", "stream": stream});
        let answer = site.post("/responses", &body).await;
        assert_eq!(answer.headers["content-type"], "application/json");
        let message = answer.error(404);
        assert!(
            message.contains("conv_nothing") && message.contains("not found"),
            "{message}"
        );
        let error: Value = serde_json::from_str(&answer.text).unwrap();
        assert_eq!(error["error"]["type"], "invalid_request_error");
        assert_eq!(error["error"]["code"], Value::Null);
    }
}
