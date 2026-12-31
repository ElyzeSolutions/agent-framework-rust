//! An agent as a model client: its limits, its end, and another agent around it.

use agent_framework_agent::{AgentClient, ChatAgent};
use agent_framework_core::types::{ChatResponse, Content, ErrorKind, Message, Role};
use agent_framework_core::{
    AgentExt as _, ChatClient as _, ChatOptions, ChatRequest, ClientInfo, Delivery, Session, Tool,
};
use agent_framework_testkit::{
    Act, ActingAgent, FakeClient, Reply, answer, in_time, kinds, say, text_updates, tool,
};
use futures_util::StreamExt as _;
use serde_json::json;

fn ask(text: &str) -> ChatRequest {
    ChatRequest::new(vec![Message::user(text)], ChatOptions::default())
}

/// A model that calls a tool, and then says a text.
fn calling(name: &str) -> FakeClient {
    let call = Content::function_call("c-1", name, "{}");
    FakeClient::new([answer(vec![call]), say("done")])
}

fn work() -> Tool {
    tool("work", &[], |_| "worked".to_owned())
}

#[tokio::test]
async fn two_requests_at_the_same_time_cannot_share_a_session() {
    let wait = FakeClient::new([Reply::Silent(Vec::new())]);
    let agent = ChatAgent::builder(wait.clone()).build().unwrap();
    let client = agent.to_client().with_session(Session::new());
    let first = tokio::spawn(client.respond(ask("one")).finish());
    in_time(async {
        while wait.open_requests() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    let second = in_time(client.respond(ask("two")).finish()).await;
    second.unwrap_err();
    assert_eq!(wait.calls(), 1);
    // The end of the first request makes the session free again.
    first.abort();
    first.await.unwrap_err();
    in_time(client.respond(ask("three")).finish())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_dropped_or_closed_stream_ends_the_run() {
    let agent = ActingAgent::new(Act::Wait(text_updates("m-1", &["one"])));
    let client = AgentClient::new(agent.clone());
    for is_dropped in [true, false] {
        let mut stream = client.respond(ask("Hi"));
        in_time(stream.next()).await.unwrap().unwrap();
        assert_eq!(agent.open_runs(), 1);
        if is_dropped {
            drop(stream);
        } else {
            in_time(stream.close()).await.unwrap();
        }
        assert_eq!(agent.open_runs(), 0);
    }
}

#[tokio::test]
async fn a_whole_answer_has_no_updates() {
    let agent = ActingAgent::streaming(&["one", "two"]);
    let client = AgentClient::new(agent).with_session(Session::new());
    let mut stream = client.respond(ask("Hi").with_delivery(Delivery::Whole));
    assert!(in_time(stream.next()).await.is_none());
    assert_eq!(in_time(stream.finish()).await.unwrap().text(), "onetwo");
}

/// The updates of a silent agent have its text, and not only the id.
#[tokio::test]
async fn the_updates_of_a_silent_agent_are_its_answer() {
    let client = AgentClient::new(ActingAgent::saying("all at once"));
    let mut stream = client.with_session(Session::new()).respond(ask("Hi"));
    let updates: Vec<_> = in_time(stream.by_ref().collect()).await;
    let updates = updates.into_iter().map(Result::unwrap);
    let joined = ChatResponse::from_updates(updates).unwrap();
    let whole = in_time(stream.finish()).await.unwrap();
    assert_eq!(joined.text(), "all at once");
    assert_eq!(joined.conversation_id, whole.conversation_id);
}

#[tokio::test]
async fn an_error_shows_only_the_start_of_a_long_id() {
    let mut request = ask("Hi");
    request.options.conversation_id = Some("é".repeat(100_000));
    let client = AgentClient::new(ActingAgent::saying("ok"));
    let error = in_time(client.respond(request).finish()).await.unwrap_err();
    assert!(error.message().len() < 1_000, "{}", error.message().len());
}

/// An option of the service can name a conversation too. Only the token for work that is not finished may pass.
#[tokio::test]
async fn no_other_option_continues_a_conversation_of_the_service() {
    let names = &["previous_response_id", "continuation_token"];
    let model = FakeClient::new([say("one"), say("two")]).with_info(ClientInfo {
        continuation_options: names,
        ..ClientInfo::default()
    });
    let agent = ChatAgent::builder(model.clone()).build().unwrap();
    let bound = agent.to_client().with_session(Session::new());
    for client in [agent.to_client(), bound] {
        assert_eq!(client.info().continuation_options, ["continuation_token"]);
        let with = |value| {
            let mut request = ask("Hi");
            let options = &mut request.options.extra;
            options.insert("previous_response_id".to_owned(), value);
            request
        };
        let calls = model.calls();
        let refused = in_time(client.respond(with(json!("resp-7"))).finish()).await;
        let error = refused.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        assert_eq!(model.calls(), calls);
        in_time(client.respond(with(json!(""))).finish())
            .await
            .unwrap();
        let sent = model.requests().pop().unwrap().options.extra;
        assert!(!sent.contains_key("previous_response_id"));
    }
}

#[test]
fn the_facts_come_from_the_model_of_the_agent() {
    let model = FakeClient::default().with_info(ClientInfo {
        provider: "openai".into(),
        model: Some("large".to_owned()),
        stores_by_default: true,
        has_no_streams: true,
        ..ClientInfo::default()
    });
    let agent = ChatAgent::builder(model).build().unwrap();
    let client = agent.to_client();
    assert_eq!(client.info().provider, "openai");
    assert_eq!(client.info().model.as_deref(), Some("large"));
    assert!(client.info().has_no_streams);
    // The service keeps something, but the caller cannot reach it.
    assert!(!client.info().stores_by_default);
    let bound = client.with_session(Session::new());
    assert!(bound.info().stores_by_default);
    let named = agent.to_builder().telemetry_provider("birds");
    let client = named.build().unwrap().to_client();
    assert_eq!(client.info().provider, "birds");
}

/// The inner agent runs its tools and the ones of the outer agent. The outer one sees the results and runs nothing again.
#[tokio::test]
async fn an_agent_around_the_client_runs_no_tool_a_second_time() {
    for is_of_outer in [false, true] {
        let (model, work) = (calling("work"), work());
        let (inner, outer) = if is_of_outer {
            (vec![], vec![work.clone()])
        } else {
            (vec![work.clone()], vec![other()])
        };
        let inner = ChatAgent::builder(model.clone()).tools(inner).build();
        let client = inner.unwrap().to_client();
        let outer = ChatAgent::builder(client).tools(outer).build().unwrap();
        let session = Session::new();
        let end = in_time(outer.run("Hi").session(&session)).await.unwrap();
        assert_eq!(work.call_count(), 1);
        assert_eq!(model.calls(), 2);
        assert_eq!(
            kinds(&end.messages),
            ["function_call", "function_result", "text"]
        );
        // The next turn sends the whole conversation, with one result for the call.
        in_time(outer.run("Again").session(&session)).await.unwrap();
        let sent = model.requests().pop().unwrap();
        assert_eq!(
            kinds(sent.messages.visible()),
            ["text", "function_call", "function_result", "text", "text"]
        );
    }
}

fn other() -> Tool {
    tool("other", &[], |_| "other".to_owned())
}

/// A caller of the client answers a question of the agent in the next request.
#[tokio::test]
async fn a_person_can_answer_a_question_of_the_agent() {
    for approved in [true, false] {
        let (model, work) = (calling("work"), work());
        let agent = ChatAgent::builder(model.clone()).tools(work.clone().needs_approval());
        let client = agent.build().unwrap().to_client();
        let client = client.with_session(Session::new());
        let asked = in_time(client.respond(ask("Hi")).finish()).await.unwrap();
        let contents = asked.messages.iter().flat_map(|message| &message.contents);
        let mut questions = contents.filter(|content| content.user_input_request);
        let decision = questions.next().unwrap().to_approval_response(approved);
        let decision = Message::new(Role::USER, vec![decision.unwrap()]);
        let mut request = ChatRequest::new(vec![decision], ChatOptions::default());
        request.options.conversation_id = asked.conversation_id;
        let end = in_time(client.respond(request).finish()).await.unwrap();
        assert_eq!(end.text(), "done");
        assert_eq!(work.call_count(), u32::from(approved));
    }
}
