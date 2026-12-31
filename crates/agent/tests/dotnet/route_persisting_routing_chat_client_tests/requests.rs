//! Requests of a run, and which client gets them.

use std::sync::Mutex;

use agent_framework_core::types::Message;
use agent_framework_core::{
    Agent as _, AgentContext, ChatOptions, MiddlewareSet, RunRequest, from_fn,
};
use serde_json::json;

use super::*;

#[tokio::test]
async fn routes_add_route_can_select_and_route_async() {
    let client = built(&["a"]).to_builder().route("b", Named::new("b"));
    let (client, session) = (client.build().unwrap(), Session::new());
    client.set_active_route(&session, "b").unwrap();
    assert_eq!(ask(&client, &session).await.unwrap(), "b");
}

#[tokio::test]
async fn routes_replace_active_route_uses_replacement_async() {
    let (client, session) = (built(&["a"]), Session::new());
    client.set_active_route(&session, "a").unwrap();
    let changed = client.to_builder().route("a", Named::new("replacement"));
    let changed = changed.build().unwrap();
    assert_eq!(ask(&changed, &session).await.unwrap(), "replacement");
}

#[tokio::test]
async fn routes_remove_active_route_throws_when_request_runs_async() {
    let (client, session) = (built(&["a", "b"]), Session::new());
    client.set_active_route(&session, "b").unwrap();
    let less = client.to_builder().without_route("b").build().unwrap();
    let error = ask(&less, &session).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("'b'"));
}

#[tokio::test]
async fn get_response_async_routes_to_active_route_async() {
    let (client, session) = (built(&["a", "b"]), Session::new());
    assert_eq!(ask(&client, &session).await.unwrap(), "a");
    client.set_active_route(&session, "b").unwrap();
    assert_eq!(ask(&client, &session).await.unwrap(), "b");
}

#[tokio::test]
async fn get_streaming_response_async_routes_to_active_route_async() {
    let (client, session) = (built(&["a", "b"]), Session::new());
    client.set_active_route(&session, "b").unwrap();
    let agent = agent_of(&client);
    let answer = in_time(agent.run("Hello").session(&session).stream().finish());
    assert_eq!(answer.await.unwrap().text(), "b");
}

/// A request that no run makes.
async fn outside_of_a_run(client: &SessionRoutes) -> ErrorKind {
    let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
    let answer = in_time(client.respond(request).finish()).await;
    answer.unwrap_err().kind()
}

#[tokio::test]
async fn get_response_async_no_run_context_throws_invalid_operation_exception_async() {
    let error = outside_of_a_run(&built(&["a"])).await;
    assert_eq!(error, ErrorKind::ChatClientInvalidRequest);
}

#[tokio::test]
async fn get_response_async_after_completed_run_does_not_use_stale_run_context_async() {
    let client = built(&["a"]);
    ask(&client, &Session::new()).await.unwrap();
    let error = outside_of_a_run(&client).await;
    assert_eq!(error, ErrorKind::ChatClientInvalidRequest);
}

#[tokio::test]
async fn get_response_async_after_nested_run_uses_outer_session_async() {
    let client = built(&["a", "b"]);
    let (outer, inner) = (Session::new(), Session::new());
    client.set_active_route(&inner, "b").unwrap();
    let (agent, seen) = (agent_of(&client), Arc::new(Mutex::new(None)));
    let slot = Arc::clone(&seen);
    let first = from_fn(move |context: &mut AgentContext, next| {
        let (agent, inner, slot) = (agent.clone(), inner.clone(), Arc::clone(&slot));
        Box::pin(async move {
            // The values of the outer run go with it, as in a tool.
            let mut request = RunRequest::new("Inner");
            request.session = Some(inner);
            request.values = context.request.values.clone();
            let answer = agent.respond(request).finish().await?;
            *slot.lock().unwrap() = Some(answer.text());
            next.run(context).await
        })
    });
    let outer_agent = ChatAgent::builder(client.clone());
    let outer_agent = outer_agent.middleware(MiddlewareSet::new().with_agent(first));
    let outer_agent = outer_agent.build().unwrap();
    let answer = in_time(outer_agent.run("Outer").session(&outer)).await;
    assert_eq!(answer.unwrap().text(), "a");
    assert_eq!(seen.lock().unwrap().as_deref(), Some("b"));
}

#[tokio::test]
async fn get_response_async_no_session_throws_invalid_operation_exception_async() {
    let error = in_time(agent_of(&built(&["a"])).run("Hello")).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("give the run a session"));
}

#[tokio::test]
async fn get_response_async_active_route_no_longer_registered_throws_invalid_operation_exception_async()
 {
    let session = Session::new();
    session.set("_session_routes", json!({"active_route": "missing"}));
    let error = ask(&built(&["a"]), &session).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
}
