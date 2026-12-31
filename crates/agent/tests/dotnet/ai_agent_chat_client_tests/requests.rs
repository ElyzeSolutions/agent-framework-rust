//! What the agent gets.

use agent_framework_agent::{AgentClient, ChatAgent};
use agent_framework_core::types::Message;
use agent_framework_core::{
    AgentContext, ChatClient as _, ChatOptions, ChatRequest, Delivery, JsonSchemaFormat,
    MiddlewareSet, ResponseFormat, Session, StopToken, Tool, from_fn,
};
use agent_framework_testkit::{Act, ActingAgent, FakeClient, in_time, say, tool};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{BOTH, OWN, agent_of, ask, bound, last, read, saying, whole};
use crate::support::texts;

#[tokio::test]
async fn as_i_chat_client_with_opt_in_returns_chat_client() {
    let client = AgentClient::new(saying("ok"));
    assert_eq!(whole(&client, ask("Hi", None)).await.text(), "ok");
}

#[tokio::test]
async fn as_i_chat_client_over_chat_client_agent_does_not_require_opt_in() {
    let client = agent_of(&FakeClient::new([say("ok")])).as_client();
    assert_eq!(whole(&client, ask("Hi", None)).await.text(), "ok");
}

#[tokio::test]
async fn as_i_chat_client_over_delegating_agent_wrapping_chat_client_agent_does_not_require_opt_in()
{
    let model = FakeClient::new([say("ok")]);
    let around = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move { next.run(context).await })
    });
    let agent = ChatAgent::builder(model.clone())
        .middleware(MiddlewareSet::new().with_agent(around))
        .build();
    let client = agent.unwrap().as_client();
    assert_eq!(whole(&client, ask("Hi", None)).await.text(), "ok");
    assert_eq!(model.requests()[0].options.temperature, Some(0.25));
}

#[tokio::test]
async fn get_response_async_without_chat_options_forwards_messages_and_null_session_and_options_async()
 {
    let agent = saying("Hello from the agent.");
    let client = AgentClient::new(agent.clone());
    let request = ChatRequest::new(vec![Message::user("Hi")], ChatOptions::default());
    let answer = whole(&client, request).await;
    assert_eq!(answer.text(), "Hello from the agent.");
    assert_eq!(agent.requests().len(), 1);
    let run = last(&agent);
    assert_eq!(texts(&run.input), ["Hi"]);
    assert!(run.session.is_none());
    assert_eq!(run.options.temperature, None);
    assert!(run.options.response_format.is_none());
}

#[tokio::test]
async fn get_response_async_with_empty_messages_forwards_empty_sequence_async() {
    let agent = saying("empty input accepted");
    let client = AgentClient::new(agent.clone());
    let answer = whole(&client, ChatRequest::default()).await;
    assert_eq!(answer.text(), "empty input accepted");
    assert_eq!(last(&agent).input, []);
}

fn with_format() -> ChatRequest {
    let mut request = ask("Hi", None);
    request.options.response_format = Some(ResponseFormat::JsonObject);
    request
}

#[tokio::test]
async fn get_response_async_with_chat_options_forwards_chat_client_agent_run_options_async() {
    let agent = saying("ok");
    whole(&AgentClient::new(agent.clone()), with_format()).await;
    let options = last(&agent).options;
    assert_eq!(options.temperature, Some(0.25));
    assert_eq!(options.response_format, Some(ResponseFormat::JsonObject));
}

#[tokio::test]
async fn get_streaming_response_async_with_chat_options_forwards_chat_client_agent_run_options_async()
 {
    let agent = ActingAgent::streaming(&["chunk"]);
    read(&AgentClient::new(agent.clone()), with_format()).await;
    let run = last(&agent);
    assert_eq!(run.delivery, Delivery::Streamed);
    let format = run.options.response_format;
    assert_eq!(format, Some(ResponseFormat::JsonObject));
}

#[tokio::test]
async fn get_response_async_with_bound_session_forwards_session_async() {
    let (agent, session) = (saying("ok"), Session::new());
    let client = AgentClient::new(agent.clone()).with_session(session.clone());
    whole(&client, ask("Hi", None)).await;
    let used = last(&agent).session.unwrap();
    assert_eq!(used.id(), session.id());
    // It is the same session, and not only one with the same id.
    assert_eq!(session.get::<u64>("runs").unwrap(), Some(1));
}

#[tokio::test]
async fn get_response_async_with_bound_session_and_no_conversation_id_reuses_bound_session_async() {
    let (agent, session) = (saying("ok"), Session::new());
    let client = AgentClient::new(agent).with_session(session.clone());
    whole(&client, ask("Hi", None)).await;
    let request = ChatRequest::new(vec![Message::user("Again")], ChatOptions::default());
    whole(&client, request).await;
    assert_eq!(session.get::<u64>("runs").unwrap(), Some(2));
}

/// Sends an id that the agent must not see. The other options stay.
async fn is_taken_out(client: &AgentClient, agent: &ActingAgent, id: &str, delivery: Delivery) {
    let request = ask("Hi", Some(id)).with_delivery(delivery);
    in_time(client.respond(request).finish()).await.unwrap();
    let options = last(agent).options;
    assert_eq!(options.conversation_id, None);
    assert_eq!(options.temperature, Some(0.25));
}

#[tokio::test]
async fn get_response_async_with_echoed_adapter_conversation_id_strips_it_before_the_agent_sees_it_async()
 {
    let agent = saying("ok");
    is_taken_out(&bound(&agent), &agent, OWN, Delivery::Whole).await;
}

#[tokio::test]
async fn get_streaming_response_async_with_echoed_adapter_conversation_id_strips_it_before_the_agent_sees_it_async()
 {
    let agent = ActingAgent::streaming(&["chunk"]);
    is_taken_out(&bound(&agent), &agent, OWN, Delivery::Streamed).await;
}

#[tokio::test]
async fn get_response_async_with_bound_session_and_blank_conversation_id_reuses_bound_session_async()
 {
    let agent = saying("ok");
    let client = bound(&agent);
    for id in ["", "   "] {
        is_taken_out(&client, &agent, id, Delivery::Whole).await;
        assert!(last(&agent).session.is_some());
        let answer = whole(&client, ask("Hi", Some(id))).await;
        assert_eq!(answer.conversation_id.as_deref(), Some(OWN));
    }
}

#[tokio::test]
async fn get_response_async_without_session_and_blank_conversation_id_normalizes_it_to_absent_on_a_clone_async()
 {
    let agent = saying("ok");
    let client = AgentClient::new(agent.clone());
    for id in ["", "   "] {
        is_taken_out(&client, &agent, id, Delivery::Whole).await;
    }
}

#[tokio::test]
async fn get_streaming_response_async_without_session_and_blank_conversation_id_normalizes_it_to_absent_on_a_clone_async()
 {
    let agent = ActingAgent::streaming(&["ok"]);
    let client = AgentClient::new(agent.clone());
    for id in ["", "   "] {
        is_taken_out(&client, &agent, id, Delivery::Streamed).await;
    }
}

#[tokio::test]
async fn get_streaming_response_async_with_cancellation_supplied_at_enumeration_forwards_token_to_agent_async()
 {
    let agent = ActingAgent::new(Act::Wait(Vec::new()));
    let client = AgentClient::new(agent.clone());
    // The reader adds its token only after the request.
    let mut stream = client.respond(ask("Hi", None));
    let reader = StopToken::new();
    stream.follow(&reader);
    let work = tokio::spawn(stream.finish());
    agent.until_open(1).await;
    reader.stop("enough");
    assert!(in_time(work).await.unwrap().is_err());
    agent.until_open(0).await;
}

fn named(name: &str) -> Tool {
    tool(name, &[], |_| "ok".to_owned())
}

#[tokio::test]
async fn get_response_async_over_chat_client_agent_applies_agent_instructions_and_tools_async() {
    let mut reply = say("Response from the service.");
    reply.conversation_id = Some("conversation-out".to_owned());
    let model = FakeClient::new([reply]);
    let agent = ChatAgent::builder(model.clone())
        .instructions("agent instructions")
        .tools(named("AgentTool"));
    let client = agent.build().unwrap().as_client();
    let mut request = ask("Hi", None);
    request.options.instructions = Some("request instructions".into());
    request.options.tools = vec![named("RequestTool")];
    let answer = whole(&client, request).await;
    assert_eq!(answer.text(), "Response from the service.");
    assert_eq!(answer.conversation_id, None);
    let options = model.requests().pop().unwrap().options;
    let instructions = "agent instructions\nrequest instructions";
    assert_eq!(options.instructions, Some(instructions.into()));
    let tools: Vec<_> = options.tools.iter().map(Tool::name).collect();
    assert_eq!(tools, ["AgentTool", "RequestTool"]);
}

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
struct WeatherReport {
    city: String,
    temperature_celsius: i32,
}

#[tokio::test]
async fn get_response_async_over_chat_client_agent_supports_structured_output_async() {
    let model = FakeClient::new([say(r#"{"city":"Seattle","temperature_celsius":12}"#)]);
    let client = agent_of(&model).as_client();
    let mut request = ask("What is the weather in Seattle?", None);
    let format = ResponseFormat::JsonSchema(JsonSchemaFormat::of::<WeatherReport>());
    request.options.response_format = Some(format.clone());
    let answer = whole(&client, request).await;
    let sent = model.requests().pop().unwrap().options.response_format;
    assert_eq!(sent, Some(format));
    let expected = WeatherReport {
        city: "Seattle".to_owned(),
        temperature_celsius: 12,
    };
    assert_eq!(answer.parse().unwrap(), Some(expected));
}

#[tokio::test]
async fn get_response_async_without_session_over_service_managed_chat_client_agent_reports_no_conversation_id_and_starts_fresh_each_call_async()
 {
    for delivery in BOTH {
        let mut reply = say("Response from the service.");
        reply.conversation_id = Some("svc".to_owned());
        let model = FakeClient::new([reply.clone(), reply]);
        let client = agent_of(&model).as_client();
        for text in ["Hi", "Again"] {
            let request = ask(text, None).with_delivery(delivery);
            let answer = in_time(client.respond(request).finish()).await.unwrap();
            assert_eq!(answer.conversation_id, None);
            let sent = model.requests().pop().unwrap();
            assert_eq!(sent.options.conversation_id, None);
            assert_eq!(texts(sent.messages.visible()), [text]);
        }
    }
}
