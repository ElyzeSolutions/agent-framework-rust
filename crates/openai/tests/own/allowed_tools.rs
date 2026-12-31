//! Which tools the model may use. `OpenAI` has a field for the list, so all tools go out and the prompt cache stays valid. A service that
//! can miss this field gets only the allowed tools.

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use agent_framework_media::realtime::{
    ClientMessage, RealtimeClient as _, RealtimeOptions, RealtimeRequest, RealtimeResponseOptions,
};
use agent_framework_openai::completions::{
    OpenAiChatCompletionClient, OpenAiChatCompletionClientBuilder, web_search,
};
use agent_framework_testkit::{FakeSocket, FakeTransport, HttpReply};
use serde_json::{Value, json};

use crate::completions::builder;
use crate::media::live;
use crate::requests::{body_of, hello, list, map, run};

fn function(name: &str) -> Tool {
    Tool::declaration(name, "", json!({"type": "object"}))
}

fn options(choice: ToolChoice) -> ChatOptions {
    let grammar = json!({"type": "custom", "custom": {"name": "grammar"}});
    ChatOptions {
        tools: vec![
            function("read"),
            function("delete"),
            Tool::service(map(grammar)),
        ],
        tool_choice: Some(choice),
        extra: map(json!({"tools": [{"type": "function", "function": {"name": "raw"}}]})),
        ..ChatOptions::default()
    }
}

fn sent(client: &OpenAiChatCompletionClient, options: ChatOptions) -> Value {
    client.prepare(&hello(options)).unwrap().to_json().unwrap()
}

fn names(body: &Value) -> Vec<String> {
    let tools = list(&body["tools"]);
    let name = |tool: &Value| {
        let kind = tool["type"].as_str().unwrap();
        tool[kind]["name"].as_str().unwrap().to_owned()
    };
    tools.iter().map(name).collect()
}

fn made(builder: OpenAiChatCompletionClientBuilder) -> OpenAiChatCompletionClient {
    builder.model("m").api_key("k").build().unwrap()
}

/// These two are `OpenAI` itself.
fn openai() -> [OpenAiChatCompletionClient; 2] {
    let europe = builder().base_url("https://eu.api.openai.com/v1");
    [made(builder()), made(europe)]
}

/// Nobody knows whether these have the field.
fn others() -> [OpenAiChatCompletionClient; 4] {
    let service = |url| builder().other_service("other", url);
    [
        made(service("http://localhost:11434/v1")),
        made(service("https://api.openai.com.evil.test/v1")),
        made(builder().base_url("https://gateway.test/v1")),
        made(builder().azure_endpoint("https://test.openai.azure.com")),
    ]
}

#[test]
fn openai_gets_all_tools_and_the_list() {
    for client in openai() {
        let free = sent(&client, options(ToolChoice::AUTO));
        for (choice, mode) in [
            (ToolChoice::AUTO, "auto"),
            (ToolChoice::REQUIRED, "required"),
        ] {
            let choice = choice.only(["raw", "grammar", "read", "unknown"]).unwrap();
            let body = sent(&client, options(choice));
            // The start of the request is the same, so the service still knows it.
            assert_eq!(body["tools"], free["tools"]);
            let tools = json!([
                {"type": "function", "function": {"name": "read"}},
                {"type": "custom", "custom": {"name": "grammar"}},
                {"type": "function", "function": {"name": "raw"}},
            ]);
            let list = json!({"mode": mode, "tools": tools});
            let expected = json!({"type": "allowed_tools", "allowed_tools": list});
            assert_eq!(body["tool_choice"], expected);
        }
        let nothing = ToolChoice::AUTO.only([""; 0]).unwrap();
        let body = sent(&client, options(nothing));
        assert_eq!(body["tools"], free["tools"]);
        assert_eq!(body["tool_choice"], "none");
    }
}

#[test]
fn another_service_gets_only_the_allowed_tools() {
    for client in others() {
        for (choice, mode) in [
            (ToolChoice::AUTO, "auto"),
            (ToolChoice::REQUIRED, "required"),
        ] {
            let choice = choice.only(["raw", "grammar", "read"]).unwrap();
            let body = sent(&client, options(choice));
            assert_eq!(names(&body), ["read", "grammar", "raw"]);
            assert_eq!(body["tool_choice"], mode);
        }
        let body = sent(&client, options(ToolChoice::AUTO.only(["x"]).unwrap()));
        assert_eq!(body.get("tools"), None);
        assert_eq!(body.get("tool_choice"), None);
    }
}

#[test]
fn a_required_call_needs_an_allowed_tool() {
    for client in openai().into_iter().chain(others()) {
        let choice = ToolChoice::REQUIRED.only(["unknown"]).unwrap();
        let error = client.prepare(&hello(options(choice))).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}

/// The search on the web is no tool in this API, so no list of the service can name it.
#[test]
fn the_search_on_the_web_goes_out_only_when_it_is_allowed() {
    let other = made(builder().base_url("https://gateway.test/v1"));
    for client in openai().into_iter().chain([other]) {
        for (name, is_there) in [("web_search", true), ("read", false)] {
            let mut options = options(ToolChoice::AUTO.only(["read", name]).unwrap());
            options.tools.push(web_search(map(json!({}))));
            let body = sent(&client, options);
            assert_eq!(body.get("web_search_options").is_some(), is_there);
        }
    }
}

/// The Responses API has the list. An empty one says that the model may use nothing.
#[test]
fn an_empty_list_is_no_choice_for_the_responses_api() {
    let free = body_of(ChatOptions {
        tools: vec![function("read")],
        tool_choice: Some(ToolChoice::AUTO.only([""; 0]).unwrap()),
        ..ChatOptions::default()
    });
    assert_eq!(free["tool_choice"], "none");
    assert_eq!(list(&free["tools"]).len(), 1);
}

/// The list names a tool of the service by its type, and an MCP server by its label.
#[test]
fn the_list_of_the_responses_api_can_have_tools_of_the_service() {
    let service = |json| Tool::service(map(json));
    let names = ["read", "docs", "web_search", "later"];
    let body = body_of(ChatOptions {
        tools: vec![
            function("read"),
            service(
                json!({"type": "mcp", "server_label": "docs", "server_url": "https://docs.test"}),
            ),
            service(json!({"type": "web_search"})),
        ],
        tool_choice: Some(ToolChoice::AUTO.only(names).unwrap()),
        ..ChatOptions::default()
    });
    let tools = json!([
        {"type": "function", "name": "read"},
        {"type": "mcp", "server_label": "docs"},
        {"type": "web_search"},
        {"type": "function", "name": "later"},
    ]);
    let expected = json!({"type": "allowed_tools", "mode": "auto", "tools": tools});
    assert_eq!(body["tool_choice"], expected);
}

fn event(message: ClientMessage) -> Result<Value, ErrorKind> {
    let socket = FakeSocket::new();
    let service = FakeTransport::new().reply(HttpReply::Socket(socket.clone()));
    run(async {
        let session = live(&service)
            .open(RealtimeRequest::default())
            .await
            .unwrap();
        let sent = session.send(message).await;
        sent.map_err(|error| error.kind())?;
        Ok(socket.sent().remove(0))
    })
}

/// The API for live sessions has no list. So it gets only the allowed tools, also for one answer.
#[test]
fn a_live_session_gets_only_the_allowed_tools() {
    let messages = |choice: &ToolChoice, tools: Option<Vec<Tool>>| {
        let session = RealtimeOptions {
            tool_choice: Some(choice.clone()),
            tools: tools.clone(),
            ..RealtimeOptions::default()
        };
        let answer = RealtimeResponseOptions {
            tool_choice: Some(choice.clone()),
            tools,
            ..RealtimeResponseOptions::default()
        };
        [
            ("session", ClientMessage::update_session(session)),
            ("response", ClientMessage::respond(answer)),
        ]
    };
    let both = || Some(vec![function("read"), function("delete")]);
    let read = ToolChoice::REQUIRED.only(["read"]).unwrap();
    for (place, message) in messages(&read, both()) {
        let sent = event(message).unwrap();
        let tools = list(&sent[place]["tools"]);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "read");
        assert_eq!(sent[place]["tool_choice"], "required");
    }
    // The session keeps the tools that it has, and this message cannot take them away.
    for (_, message) in messages(&read, None) {
        assert_eq!(event(message), Err(ErrorKind::InvalidValue));
    }
    let nothing = ToolChoice::REQUIRED.only(["unknown"]).unwrap();
    for (_, message) in messages(&nothing, both()) {
        assert_eq!(event(message), Err(ErrorKind::InvalidValue));
    }
}
