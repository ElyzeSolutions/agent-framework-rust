//! The client inside of the tool loop.
//!
//! Python has the loop in the client or in an agent. In Rust it is a part of its own, so these tests put the client into it.

use agent_framework_agent::FileHistory;
use agent_framework_anthropic::request::{shell, web_search};
use agent_framework_core::types::{Content, ErrorKind, Message};
use agent_framework_core::{
    ChatClient, ChatOptions, ContextProvider, HistoryStore, Instructions, Session, Tool,
    ToolChoice, Turn,
};
use agent_framework_skills::{InlineSkill, SkillFrontmatter, SkillsProvider};
use agent_framework_testkit::{Play, Played, tool};
use serde_json::{Value, json};

use crate::answers::{call_block, close_block, input_delta, open_block, text_events, turn};
use crate::live::LiveService;
use crate::requests::{Service, builder, client_of, hello, list, message, whole, with_tools};

/// All blocks of a request with their type and the id of their call.
fn blocks_of(body: &Value, kinds: &[&str]) -> Vec<(String, String)> {
    let messages = list(&body["messages"]);
    let blocks = messages
        .iter()
        .flat_map(|message| list(&message["content"]));
    let named = blocks.filter_map(|block| {
        let kind = block["type"].as_str()?;
        let id = block["id"].as_str().or(block["tool_use_id"].as_str())?;
        kinds
            .contains(&kind)
            .then(|| (kind.to_owned(), id.to_owned()))
    });
    named.collect()
}

fn called(id: &str, name: &str, input: Value) -> Value {
    let block = json!({"type": "tool_use", "id": id, "name": name, "input": input});
    message(json!([block]), "tool_use")
}

fn said(text: &str) -> Value {
    message(json!([{"type": "text", "text": text}]), "end_turn")
}

#[tokio::test]
async fn test_anthropic_shell_tool_is_invoked_in_function_loop() {
    let run = tool("run_local_shell", &["command"], |it| {
        format!("executed: {}", it["command"].as_str().unwrap())
    });
    let own = shell(run.clone()).unwrap();
    let service = Service::answers([
        called("call_bash_loop", "bash", json!({"command": "pwd"})),
        said("Done"),
    ]);
    let play = Play::with_client(client_of(&service), with_tools(vec![own]));
    let answer = play.whole().await.unwrap();
    assert_eq!(run.call_count(), 1);
    assert_eq!(answer.response.text(), "Done");
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    let expected = [("tool_result".to_owned(), "call_bash_loop".to_owned())];
    assert_eq!(blocks_of(&bodies[1], &["tool_result"]), expected);
    assert!(bodies[1]["messages"].to_string().contains("executed: pwd"));
}

fn weather() -> Tool {
    tool("get_weather", &["city"], |it| {
        format!("sunny in {}", it["city"])
    })
}

#[tokio::test]
async fn test_function_loop_keeps_parallel_tool_use_disabled_after_required_tool_choice() {
    let service = Service::answers([
        called("toolu_1", "get_weather", json!({"city": "Paris"})),
        called("toolu_2", "get_weather", json!({"city": "Rome"})),
        said("Sunny in both."),
    ]);
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::REQUIRED),
        allow_multiple_tool_calls: Some(false),
        ..with_tools(vec![weather()])
    };
    let play = Play::with_client(client_of(&service), options);
    let play = play.config(|config| config.limits.model_calls = 5);
    play.whole().await.unwrap();
    let choices: Vec<_> = service
        .bodies()
        .iter()
        .map(|it| it["tool_choice"].clone())
        .collect();
    let auto = json!({"type": "auto", "disable_parallel_tool_use": true});
    let any = json!({"type": "any", "disable_parallel_tool_use": true});
    assert_eq!(choices, [any, auto.clone(), auto]);
}

#[tokio::test]
async fn test_non_streaming_local_tool_call_with_invalidating_stop_reason_raises() {
    for reason in ["max_tokens", "refusal"] {
        let own = tool("local_tool", &["value"], |it| it["value"].to_string());
        let mut answer = called("local-call", "local_tool", json!({"value": "a"}));
        answer["stop_reason"] = reason.into();
        let service = Service::answers([answer]);
        let play = Play::with_client(client_of(&service), with_tools(vec![own.clone()]));
        let error = play.whole().await.err().unwrap();
        assert_eq!(error.kind(), ErrorKind::ResponseInvalidated);
        assert!(error.to_string().contains("Anthropic invalidated"));
        assert_eq!(
            (own.call_count(), service.requests().len()),
            (0, 1),
            "{reason}"
        );
    }
}

#[tokio::test]
async fn test_valid_streaming_local_tool_call_executes_and_continues() {
    let own = tool("local_tool", &["value"], |it| {
        format!("found {}", it["value"])
    });
    let events = [
        open_block(0, call_block("tool_use", "local-call", "local_tool")),
        input_delta(0, "{\"value\": \"a\"}"),
        close_block(0),
    ];
    let service = Service::streams([
        turn("tool-response", &events, "tool_use"),
        turn("final-response", &text_events(0, "done"), "end_turn"),
    ]);
    let played = Play::with_client(client_of(&service), with_tools(vec![own.clone()]));
    let played = played.stream().await;
    assert_eq!((own.call_count(), service.requests().len()), (1, 2));
    assert!(
        played
            .contents()
            .any(|it| it.as_function_result().is_some())
    );
    assert_eq!(played.response().text(), "done");
}

#[tokio::test]
async fn test_streaming_parallel_server_tool_use_replays_streamed_input() {
    let own = tool("local_value", &[], |_| "local-ok".into());
    let events = [
        open_block(0, call_block("tool_use", "toolu_local", "local_value")),
        close_block(0),
        open_block(
            1,
            call_block("server_tool_use", "srvtoolu_search", "web_search"),
        ),
        input_delta(1, "{\"query\": \"agent framework"),
        input_delta(1, " release\"}"),
        close_block(1),
    ];
    let service = Service::streams([
        turn("tool-response", &events, "tool_use"),
        turn("final-response", &[], "end_turn"),
    ]);
    let options = with_tools(vec![web_search(), own.clone()]);
    let played = Play::with_client(client_of(&service), options)
        .stream()
        .await;
    assert!(played.end.is_ok());
    let bodies = service.bodies();
    assert_eq!((own.call_count(), bodies.len()), (1, 2));
    let kinds = ["tool_use", "server_tool_use", "tool_result"];
    let expected = [
        ("tool_use", "toolu_local"),
        ("server_tool_use", "srvtoolu_search"),
        ("tool_result", "toolu_local"),
    ];
    let expected = expected.map(|(kind, id)| (kind.to_owned(), id.to_owned()));
    assert_eq!(blocks_of(&bodies[1], &kinds), expected);
    let replayed = bodies[1]["messages"][1]["content"][1].clone();
    assert_eq!(
        replayed["input"],
        json!({"query": "agent framework release"})
    );
}

/// The parts of an agent that matter here: the instructions of the options, then the ones of each provider.
#[tokio::test]
async fn test_agent_run_preserves_structured_system_blocks() {
    let own = [
        json!({"type": "text", "text": "Stable instructions that should be cached.",
               "cache_control": {"type": "ephemeral", "ttl": "1h"}}),
        json!({"type": "text", "text": "Dynamic request context that should not be cached."}),
    ];
    for has_skills in [false, true] {
        let mut instructions = Instructions::Parts(own.to_vec());
        let mut before = Turn::default();
        if has_skills {
            let about = "A generic standalone example skill.";
            let facts = SkillFrontmatter::new("example-skill", about).unwrap();
            let skill =
                InlineSkill::new(facts, "Use this generic skill when asked for an example.");
            let provider = SkillsProvider::new([skill]);
            let provider = provider.load_without_approval().read_without_approval();
            provider.before_run(&mut before).await.unwrap();
        }
        for more in before.instructions {
            instructions = instructions.join(more);
        }
        let service = Service::answers([said("ok")]);
        let options = ChatOptions {
            instructions: Some(instructions),
            ..with_tools(before.tools)
        };
        client_of(&service)
            .respond(whole(hello(options)))
            .finish()
            .await
            .unwrap();
        let system = list(&service.bodies()[0]["system"]);
        // The start must stay the same for the cache.
        assert_eq!(system[..2], own);
        assert_eq!(system.len(), 2 + usize::from(has_skills));
        if has_skills {
            assert_eq!(system[2]["type"], "text");
            assert!(
                system[2]["text"]
                    .as_str()
                    .unwrap()
                    .contains("example-skill")
            );
        }
    }
}

fn mixed_answers() -> [Value; 2] {
    let calls = json!([
        {"type": "server_tool_use", "id": "srvtoolu_search", "name": "web_search",
         "input": {"query": "Microsoft Agent Framework"}},
        {"type": "tool_use", "id": "toolu_local", "name": "local_value", "input": {}},
    ]);
    let found = json!([
        {"type": "web_search_tool_result", "tool_use_id": "srvtoolu_search", "content": [{
            "type": "web_search_result", "url": "https://example.com/framework",
            "title": "Microsoft Agent Framework", "encrypted_content": "opaque-search-state", "page_age": null}]},
        {"type": "text", "text": "first turn complete"},
    ]);
    [message(calls, "tool_use"), message(found, "end_turn")]
}

/// Python does it with an agent. Here the test loads and saves the history itself, as an agent does.
#[tokio::test]
async fn test_agent_file_history_replays_server_tool_transcript_end_to_end() {
    let folder = tempfile::tempdir().unwrap();
    let own = tool("local_value", &[], |_| "local-ok".into());
    let options = with_tools(vec![web_search(), own.clone()]);
    let input = Message::user("Search for Agent Framework and call local_value.");
    let session = Session::with_id("anthropic-server-tool-history");
    let history = FileHistory::new(folder.path()).unwrap();

    let service = Service::answers(mixed_answers());
    let play = Play::with_client(client_of(&service), options.clone());
    let answer = play
        .messages(vec![input.clone()])
        .whole()
        .await
        .unwrap()
        .response;
    assert!(answer.text().contains("first turn complete"));
    let bodies = service.bodies();
    assert_eq!((own.call_count(), bodies.len()), (1, 2));
    let sent = list(&bodies[1]["messages"]);
    let roles: Vec<_> = sent.iter().map(|it| it["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["user", "assistant", "user"]);
    let content = list(&sent[1]["content"]);
    assert_eq!(
        crate::requests::types(&content),
        ["server_tool_use", "tool_use"]
    );
    assert_eq!(sent[2]["content"][0]["tool_use_id"], "toolu_local");
    let mut messages = vec![input];
    messages.extend(answer.messages);
    history.save(&session, &messages).await.unwrap();

    // Another process reads the file.
    let history = FileHistory::new(folder.path()).unwrap();
    let mut messages = history.load(&session).await.unwrap();
    let contents = messages.iter().flat_map(|it| &it.contents);
    let calls = contents
        .clone()
        .filter(|it| it.as_function_call().is_some());
    assert_eq!(calls.count(), 2);
    assert!(contents.clone().any(|it| it.as_function_result().is_some()));
    messages.push(Message::user("Use the prior result and reply briefly."));
    let service = Service::answers([said("history replay complete")]);
    let play = Play::with_client(client_of(&service), options).messages(messages);
    let answer = play.whole().await.unwrap().response;
    assert_eq!(answer.text(), "history replay complete");
    assert_eq!((own.call_count(), service.requests().len()), (1, 1));

    let sent = list(&service.bodies()[0]["messages"]);
    let holder = |kind: &str| {
        let has = |message: &&Value| {
            list(&message["content"])
                .iter()
                .any(|block| block["type"] == kind)
        };
        sent.iter().find(has).unwrap()
    };
    assert_eq!(holder("server_tool_use")["role"], "assistant");
    assert_eq!(holder("tool_result")["role"], "user");
    let results = holder("web_search_tool_result");
    assert_eq!(results["role"], "assistant");
    let blocks = list(&results["content"]);
    let result = blocks
        .iter()
        .find(|it| it["type"] == "web_search_tool_result")
        .unwrap();
    assert_eq!(
        result["content"][0]["encrypted_content"],
        "opaque-search-state"
    );
}

/// The call that this request asks a person about. It has the name of its own tool, in the updates and in the answer.
fn check_asked(played: &Played, name: &str, command: &str) -> String {
    let named: Vec<_> = played
        .contents()
        .filter_map(Content::as_function_call)
        .filter(|call| !call.name.is_empty())
        .map(|call| call.name.as_str())
        .collect();
    assert!(
        !named.is_empty() && named.iter().all(|it| *it == name),
        "{named:?}"
    );
    let asked = played.contents().filter_map(Content::as_approval_request);
    assert_eq!(asked.count(), 1);

    let messages = &played.response().messages;
    let contents: Vec<_> = messages.iter().flat_map(|it| &it.contents).collect();
    let calls = contents.iter().filter_map(|it| it.as_function_call());
    let requests = contents.iter().filter_map(|it| it.as_approval_request());
    let (calls, requests): (Vec<_>, Vec<_>) = (calls.collect(), requests.collect());
    let ([call], [request]) = (&calls[..], &requests[..]) else {
        panic!("{contents:?}")
    };
    for call in [*call, request.function_call.as_function_call().unwrap()] {
        assert_eq!(
            (call.name.as_str(), call.call_id.as_str()),
            (name, "shared-approval-call")
        );
        assert_eq!(
            Value::from(call.arguments_map()),
            json!({"command": command})
        );
    }
    assert_eq!(Some(&request.id), call.id.as_ref());
    request.id.clone()
}

#[tokio::test]
async fn test_concurrent_streams_keep_approval_requests_request_local() {
    let (service, sides) = LiveService::new::<2>();
    let client = builder().model("m").transport(service).build().unwrap();
    let play = |name: &str| {
        let run = tool(name, &["command"], |it| it["command"].to_string());
        let own = shell(run.needs_approval()).unwrap();
        Play::with_client(client.clone(), with_tools(vec![own])).stream()
    };
    // The two answers come in turns, one event of each.
    let answers = async {
        let events = ["first", "second"].map(|command| {
            let input = format!("\"{command}\"}}");
            let events = [
                open_block(0, call_block("tool_use", "shared-approval-call", "bash")),
                input_delta(0, "{\"command\":"),
                input_delta(0, &input),
                close_block(0),
            ];
            turn(&format!("{command}-response"), &events, "tool_use")
        });
        for (first, second) in events[0].iter().zip(&events[1]) {
            for (side, event) in sides.iter().zip([first, second]) {
                side.push(std::slice::from_ref(event));
                tokio::task::yield_now().await;
            }
        }
    };
    let (first, second, ()) = tokio::join!(play("first_shell"), play("second_shell"), answers);
    let first = check_asked(&first, "first_shell", "first");
    let second = check_asked(&second, "second_shell", "second");
    assert_ne!(first, second);
}
