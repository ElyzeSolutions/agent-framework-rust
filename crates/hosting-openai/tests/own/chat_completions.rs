//! Runs behind Chat Completions.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, Annotation, Content, Error, ErrorKind, FinishReason, FunctionCall, Message,
    Result, Role,
};
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_hosting_openai::chat_completions::{
    ChatCompletionsReply, ChatCompletionsServer, CompletionEvent, CompletionReader,
};
use agent_framework_testkit::{Act, ActingAgent, agent_update, in_time, text_updates};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use crate::site::Site;

/// A key that the client of a hosted agent trusts.
const HOSTED_SESSION_KEY: &str = "foundry_hosted_agent_session_id";

fn server(agent: &ActingAgent) -> ChatCompletionsServer {
    ChatCompletionsServer::new(AgentState::new(agent.clone()))
}

fn site(server: &ChatCompletionsServer) -> Site {
    Site::new(|rule, limits| server.router(rule, limits))
}

fn body(streams: bool) -> Value {
    json!({"messages": [{"role": "user", "content": "Hi"}], "stream": streams})
}

fn message(role: Role, contents: Vec<Content>) -> Message {
    Message::new(role, contents)
}

async fn read(server: &ChatCompletionsServer) -> CompletionReader {
    let body = serde_json::from_value(body(true)).unwrap();
    let reply = server.create(&Owner::new("ana").unwrap(), &body).await;
    match reply.unwrap() {
        ChatCompletionsReply::Events(events) => events,
        ChatCompletionsReply::Done(answer) => panic!("{answer}"),
    }
}

/// The deltas of a complete answer in one message, and the reason of its end.
async fn joined(server: &ChatCompletionsServer) -> (Value, Value) {
    let events = in_time(read(server).await.collect::<Vec<_>>()).await;
    let (last, events) = events.split_last().unwrap();
    assert_eq!(*last, CompletionEvent::Done);
    let mut message = json!({"content": "", "annotations": [], "tool_calls": []});
    let mut reason = Value::Null;
    for event in events {
        let CompletionEvent::Chunk(chunk) = event else {
            panic!("{event:?}");
        };
        let choice = &chunk["choices"][0];
        reason = choice["finish_reason"].clone();
        for (key, value) in choice["delta"].as_object().unwrap() {
            match value {
                Value::Array(more) => {
                    message[key].as_array_mut().unwrap().extend(more.clone());
                }
                Value::String(more) if key == "content" => {
                    message[key] = json!(message[key].as_str().unwrap().to_owned() + more);
                }
                other => message[key] = other.clone(),
            }
        }
    }
    (message, reason)
}

fn both(messages: Vec<Message>) -> Act {
    let updates = messages.iter().enumerate().map(|(index, message)| {
        let mut update = agent_update(Some(&format!("m{index}")), message.contents.clone());
        update.role = Some(message.role.clone());
        update
    });
    Act::Both(updates.collect(), Box::new(AgentResponse::new(messages)))
}

#[tokio::test]
async fn chunks_say_the_same_as_the_whole_answer() {
    let note = |start: i64, end: i64| {
        let region = json!([{"type": "text_span", "start_index": start, "end_index": end}]);
        let note = Annotation::citation().with("url", "https://example.com/a");
        note.with("title", "A").with("annotated_regions", region)
    };
    let act = both(vec![
        message(
            Role::ASSISTANT,
            vec![
                Content::text("Zürich.").with_annotation(note(0, 6)),
                Content::function_call("own", "look", "{}"),
            ],
        ),
        message(
            Role::TOOL,
            vec![Content::function_result("own", "secret note")],
        ),
        message(
            Role::ASSISTANT,
            vec![
                Content::text("Bern").with_annotation(note(0, 4)),
                Content::hosted_file("file_1"),
                Content::reasoning("secret thought"),
            ],
        ),
    ]);
    let server = server(&ActingAgent::new(act));
    let whole = site(&server).post("/chat/completions", &body(false)).await;
    assert!(
        !whole.text.contains("secret") && !whole.text.contains("look"),
        "{}",
        whole.text
    );
    let whole = whole.json();
    let whole = &whole["choices"][0];
    let (streamed, reason) = joined(&server).await;
    assert_eq!(
        (&whole["finish_reason"], &reason),
        (&json!("stop"), &json!("stop"))
    );
    assert_eq!(whole["message"]["content"], "Zürich.Bern\nfile_1\n");
    assert_eq!(streamed["content"], whole["message"]["content"]);
    assert_eq!(streamed["annotations"], whole["message"]["annotations"]);
    let places = whole["message"]["annotations"].as_array().unwrap().iter();
    let places: Vec<_> = places
        .map(|note| {
            (
                note["url_citation"]["start_index"].clone(),
                note["url_citation"]["end_index"].clone(),
            )
        })
        .collect();
    assert_eq!(places, [(json!(0), json!(6)), (json!(7), json!(11))]);
}

#[tokio::test]
async fn an_agent_without_pieces_gives_its_whole_answer() {
    let (message, _) = joined(&server(&ActingAgent::saying("Hello."))).await;
    assert_eq!(message["content"], "Hello.");
}

fn with_call(reason: Option<FinishReason>) -> Act {
    let call = Content::from(FunctionCall::new("call_1", "pay", "{\"amount\":1"));
    let mut answer = AgentResponse::new(vec![message(Role::ASSISTANT, vec![call.clone()])]);
    answer.finish_reason = reason;
    Act::Both(vec![agent_update(Some("m"), vec![call])], Box::new(answer))
}

#[tokio::test]
async fn a_call_of_a_cut_answer_never_reaches_the_caller() {
    for reason in [FinishReason::LENGTH, FinishReason::CONTENT_FILTER] {
        let server = server(&ActingAgent::new(with_call(Some(reason))));
        let answer = site(&server).post("/chat/completions", &body(false)).await;
        assert!(!answer.text.contains("pay"));
        answer.error(500);
        let events = in_time(read(&server).await.collect::<Vec<_>>()).await;
        assert!(!format!("{events:?}").contains("pay"));
        assert!(matches!(events.last(), Some(CompletionEvent::Failed(_))));
    }
}

/// A call that came before the line broke is not shown, although the agent sent it.
#[tokio::test]
async fn a_call_of_a_broken_answer_never_reaches_the_caller() {
    let call = Content::function_call("call_1", "pay", "{}");
    let error = Error::new(ErrorKind::Agent, "secret reason");
    let act = Act::Break(vec![agent_update(Some("m"), vec![call])], error);
    let events = in_time(
        read(&server(&ActingAgent::new(act)))
            .await
            .collect::<Vec<_>>(),
    )
    .await;
    let text: String = events.iter().map(CompletionEvent::to_sse).collect();
    assert!(!text.contains("pay") && !text.contains("secret") && !text.contains("[DONE]"));
}

/// The API has no form for the question, so the run fails. The agent never gets an answer that nobody gave.
#[tokio::test]
async fn an_approval_has_no_form_here() {
    let call = FunctionCall::new("call_1", "pay", "{}");
    let question = Content::approval_request("ask_1", call);
    let act = both(vec![message(Role::ASSISTANT, vec![question])]);
    let site = site(&server(&ActingAgent::new(act)));
    let answer = site.post("/chat/completions", &body(false)).await;
    assert_eq!(answer.error(500), "An internal server error occurred.");
}

#[tokio::test]
async fn a_request_needs_an_owner() {
    let site = site(&server(&ActingAgent::saying("Hi")));
    let nobody = Site { person: "", ..site };
    nobody
        .post("/chat/completions", &body(false))
        .await
        .error(401);
}

/// Each run has a session of its own, and nothing of it stays.
#[tokio::test]
async fn nothing_stays_after_a_run() {
    let agent = ActingAgent::saying("Hi");
    let state = AgentState::new(agent.clone());
    let site = site(&ChatCompletionsServer::new(state.clone()));
    for _ in 0..2 {
        site.post("/chat/completions", &body(false)).await.json();
    }
    let sessions = agent
        .requests()
        .into_iter()
        .map(|request| request.session.unwrap());
    let sessions: Vec<_> = sessions.collect();
    assert_ne!(sessions[0].id(), sessions[1].id());
    assert_eq!(state.busy_sessions(), 0);
}

/// The state of a session is the business of the server, whatever a request says.
#[tokio::test]
async fn a_request_cannot_write_into_the_session() {
    let agent = ActingAgent::saying("Hi");
    let mut body = body(false);
    body["metadata"] = json!({HOSTED_SESSION_KEY: "ben"});
    body[HOSTED_SESSION_KEY] = json!("ben");
    let answer = site(&server(&agent)).post("/chat/completions", &body).await;
    answer.json();
    let session = agent.requests().remove(0).session.unwrap();
    assert_eq!(session.get::<Value>(HOSTED_SESSION_KEY).unwrap(), None);
}

#[tokio::test]
async fn a_caller_who_leaves_stops_the_run() {
    let agent = ActingAgent::new(Act::Wait(text_updates("m", &["One "])));
    let mut events = read(&server(&agent)).await;
    in_time(events.next()).await.unwrap();
    agent.until_open(1).await;
    drop(events);
    agent.until_open(0).await;
    // The caller of a whole answer leaves.
    let server = server(&agent);
    let waiting = tokio::spawn(async move {
        site(&server).post("/chat/completions", &body(false)).await;
    });
    agent.until_open(1).await;
    waiting.abort();
    agent.until_open(0).await;
}

#[tokio::test]
async fn a_slow_reader_stops_the_agent_for_this_time() {
    let update = text_updates("m", &["again "]).remove(0);
    let agent = ActingAgent::new(Act::Endless(Box::new(update)));
    let mut events = read(&server(&agent)).await;
    in_time(events.next()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let sent = agent.sent();
    assert!(sent < 100, "{sent}");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(agent.sent(), sent);
}

#[tokio::test]
async fn a_panic_is_an_error_for_the_caller() {
    let server = server(&ActingAgent::new(Act::Panic));
    site(&server)
        .post("/chat/completions", &body(false))
        .await
        .error(500);
    let events = in_time(read(&server).await.collect::<Vec<_>>()).await;
    assert!(matches!(events.last(), Some(CompletionEvent::Failed(_))));
}

#[tokio::test]
async fn a_caller_who_leaves_does_not_wait_for_the_agent() {
    let made = Arc::new(());
    let waiting = Arc::downgrade(&made);
    let state = AgentState::from_factory_each_time("agent", move || {
        let waiting = waiting.upgrade();
        async move {
            let agent = std::future::pending::<Result<ActingAgent>>().await;
            drop(waiting);
            agent
        }
    });
    let until = async |count: usize| {
        in_time(async {
            while Arc::strong_count(&made) != count {
                tokio::task::yield_now().await;
            }
        })
        .await;
    };

    let mut events = read(&ChatCompletionsServer::new(state)).await;
    in_time(events.next()).await.unwrap();
    until(2).await;
    drop(events);
    until(1).await;
}

/// The service counts its calls from one in each answer. The agent ran the first call, and the caller must run the second one.
#[tokio::test]
async fn an_open_call_with_the_id_of_a_finished_one_reaches_the_caller() {
    let call = |id: &str, name: &str| {
        let mut call = FunctionCall::new("call_1", name, "{}");
        call.id = Some(id.to_owned());
        Content::from(call)
    };
    let mut found = Content::function_result("call_1", "found");
    found.as_function_result_mut().unwrap().id = Some("a".to_owned());
    let act = both(vec![
        message(Role::ASSISTANT, vec![call("a", "look")]),
        message(Role::TOOL, vec![found]),
        message(Role::ASSISTANT, vec![call("b", "pay")]),
    ]);
    let server = server(&ActingAgent::new(act));
    let whole = site(&server).post("/chat/completions", &body(false)).await;
    let whole = whole.json();
    let whole = &whole["choices"][0]["message"]["tool_calls"];
    let (streamed, reason) = joined(&server).await;
    assert_eq!(reason, "tool_calls");
    for calls in [whole, &streamed["tool_calls"]] {
        let calls = calls.as_array().unwrap().iter();
        let names: Vec<_> = calls.map(|call| &call["function"]["name"]).collect();
        assert_eq!(names, ["pay"]);
    }
}
