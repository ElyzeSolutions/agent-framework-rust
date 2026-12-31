//! `OpenAIResponsesHostingTests.cs`
//!
//! The routes with an agent are the tests of Python in `hosting_responses::test_http_round_trip`.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, JsonMap, Message, Result};
use agent_framework_core::{Agent, StopToken};
use agent_framework_hosting::{Owner, WorkflowState};
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::responses::{
    ResponseHead, create_response_id, responses_from_run, responses_session_id, responses_to_run,
};
use agent_framework_orchestrations::SequentialBuilder;
use agent_framework_testkit::{Act, ActingAgent};
use axum::Router;
use axum::routing::post;
use serde_json::{Value, json};

use crate::site::Site;

/// An agent that says how many messages it got.
fn counting(name: &'static str) -> Arc<dyn Agent> {
    let act = Act::decide(move |request| Act::say(format!("{name}:{}", request.input.len())));
    Arc::new(ActingAgent::new(act).with_info(|info| info.name = Some(name.into())))
}

/// The route of a program: it reads the request, runs the workflow of this conversation and writes the answer.
async fn answer(state: WorkflowState, body: String) -> Result<String> {
    let body: JsonMap = serde_json::from_str(&body).unwrap();
    let run = responses_to_run(&body, &AllowedOptions::only([""; 0])).unwrap();
    let id = responses_session_id(&body).unwrap();
    let id = id.map_or_else(create_response_id, |found| found.id().to_owned());

    let key = state.key(&Owner::new("ana")?, &id)?;
    let turn = state.open(&key, &StopToken::new()).await?;
    let result = turn.run(|workflow| workflow.run(run.messages)).await?;

    let answers = result.outputs::<AgentResponse>();
    let texts: Vec<_> = answers.iter().map(AgentResponse::text).collect();
    let answer = AgentResponse {
        messages: vec![Message::assistant(texts.join(" "))],
        ..AgentResponse::default()
    };
    let head = ResponseHead::new(create_response_id(), Some(&id));
    Ok(Value::Object(responses_from_run(&answer, &head)?).to_string())
}

#[tokio::test]
async fn workflow_route_run_then_resume_advances_checkpoint_across_turns_async() {
    let state = WorkflowState::new("WriteAndReview", async || {
        let agents = [counting("writer"), counting("reviewer")];
        SequentialBuilder::new(agents)
            .name("WriteAndReview")
            .build()
    });
    let shared = state.clone();
    let route = post(async move |body: String| answer(shared, body).await.unwrap());
    let site = Site::new(|_, _| Router::new().route("/responses", route));

    let body = json!({"input": "draft this", "conversation": "conv_it_1"});
    let first = site.post("/responses", &body).await.json();
    let body = json!({"input": "and again", "conversation": "conv_it_1"});
    let second = site.post("/responses", &body).await.json();

    for answer in [&first, &second] {
        assert!(answer["id"].as_str().unwrap().starts_with("resp_"));
        assert_eq!(answer["conversation"]["id"], "conv_it_1");
        let text = answer["output"][0]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("reviewer:"), "{text}");
    }
    assert_ne!(first["id"], second["id"]);
    // The state of the conversation is still there, and nobody else has it.
    let open = async |person: &str| {
        let key = state.key(&Owner::new(person).unwrap(), "conv_it_1");
        let turn = state.open(&key.unwrap(), &StopToken::new()).await.unwrap();
        turn.workflow().last_checkpoint_id()
    };
    assert!(open("ana").await.is_some());
    assert!(open("ben").await.is_none());
}
