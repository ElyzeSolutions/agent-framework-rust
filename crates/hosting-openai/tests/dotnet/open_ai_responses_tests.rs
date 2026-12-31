use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_core::{ChatOptions, ToolRunner};
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::responses::{
    Continuation, ResponseHead, responses_from_run, responses_session_id, responses_to_run,
};
use serde_json::{Value, json};

use crate::server::text;

fn functions() -> AllowedOptions {
    AllowedOptions::only(["function_tools"])
}

#[test]
fn to_agent_run_request_dangerous_client_function_opt_in_without_tools_returns_null_options() {
    let body = json!({"input": "Hello there"});
    let run = responses_to_run(body.as_object().unwrap(), &functions()).unwrap();
    let none = ChatOptions::default();
    assert_eq!(format!("{:?}", run.options), format!("{none:?}"));
}

#[test]
fn to_agent_run_request_dangerous_client_function_opt_in_returns_run_options() {
    let tool =
        json!({"type": "function", "name": "client_function", "parameters": {"type": "object"}});
    let body = json!({"input": "Hello there", "tools": [tool]});
    let run = responses_to_run(body.as_object().unwrap(), &functions()).unwrap();
    let [tool] = run.options.tools.as_slice() else {
        panic!("one tool");
    };
    assert_eq!(tool.name(), "client_function");
    assert!(matches!(tool.runner(), ToolRunner::Host));
}

fn session_id(body: &Value) -> Option<Continuation> {
    responses_session_id(body.as_object().unwrap()).unwrap()
}

#[test]
fn get_session_store_id_conversation_id_is_returned() {
    let body = json!({"input": "hi", "conversation": "conv_xyz"});
    assert_eq!(
        session_id(&body),
        Some(Continuation::Conversation("conv_xyz".to_owned()))
    );
}

/// .NET prefers the older answer. Python and the service of `OpenAI` refuse a request with both.
#[test]
fn get_session_store_id_both_present_prefers_previous_response_id() {
    let body =
        json!({"input": "hi", "previous_response_id": "resp_abc", "conversation": "conv_xyz"});
    assert!(responses_session_id(body.as_object().unwrap()).is_err());
}

#[test]
fn write_response_renders_id_and_output_text() {
    let message = Message::new(Role::ASSISTANT, vec![Content::text("Hello from the agent")]);
    let answer = AgentResponse::new(vec![message]);
    let head = ResponseHead::new("resp_test123", Some("conv_1"));
    let payload = Value::Object(responses_from_run(&answer, &head).unwrap());
    assert_eq!(payload["id"], "resp_test123");
    assert_eq!(payload["conversation"]["id"], "conv_1");
    assert_eq!(text(&payload), "Hello from the agent");
}
