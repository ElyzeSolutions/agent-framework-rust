//! The connections of the toolboxes that a host knows.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::ChatResponse;
use agent_framework_foundry::FoundryToolbox;
use agent_framework_foundry::toolbox::ToolboxSet;
use agent_framework_foundry_hosting::FoundryServer;
use agent_framework_foundry_hosting_responses::ResponsesHost;
use agent_framework_testkit::{Act, FakeClient, answer, in_time, say};
use serde_json::json;

use crate::support::models::shared;
use crate::support::sessions::until;
use crate::support::{Caller, agent, call, host as host_for, host_of, hosted, local};
use crate::toolboxes::{CALL_ID, Remote};

fn asks(id: &str) -> ChatResponse {
    answer(vec![call(id, "get_weather", json!("{}"))])
}

/// A host for an agent that asks for the weather in each of two answers.
fn host(toolbox: &FoundryToolbox) -> ResponsesHost {
    let replies = [asks("call-a"), say("Sunny."), asks("call-b"), say("Sunny.")];
    host_with(toolbox, replies)
}

fn host_with(toolbox: &FoundryToolbox, replies: [ChatResponse; 4]) -> ResponsesHost {
    let agent = ChatAgent::builder(FakeClient::new(replies)).tool_source(toolbox.clone());
    let set = ToolboxSet::new([toolbox.clone()]);
    host_of(shared(agent.build().unwrap())).toolboxes(set)
}

/// The connection of one request is never the one of another request, and it ends with its answer.
#[tokio::test]
async fn a_hosted_request_ends_its_own_connection() {
    let remote = Remote::start().await;
    let server = FoundryServer::from(hosted("sandbox-1")).with(host(&remote.toolbox()));
    let caller = Caller::of(server.unwrap());
    for (count, name, is_stream) in [(1, "call-1", false), (2, "call-2", true)] {
        let caller = caller.as_user("user-1").with_header(CALL_ID, name);
        caller
            .say("How is the weather?", is_stream)
            .await
            .complete();
        until(|| remote.ends() == count).await;
        let ids = remote.headers("tools/call", CALL_ID);
        assert_eq!(ids.len(), count);
        assert_eq!(ids.last().unwrap().as_deref(), Some(name));
    }
}

/// The service gives the id of a call. Two answers with the same id still have a connection each, so the first one that ends does not
/// take the connection of the other one.
#[tokio::test]
async fn two_answers_for_one_call_have_their_own_connections() {
    let remote = Remote::start().await;
    let gate = remote.hold("tools/call");
    let replies = [asks("call-a"), asks("call-b"), say("Sunny."), say("Sunny.")];
    let host = host_with(&remote.toolbox(), replies);
    let server = FoundryServer::from(hosted("sandbox-1")).with(host);
    let caller = Caller::of(server.unwrap()).as_user("user-1");
    let caller = caller.with_header(CALL_ID, "call-1");
    let both = async {
        gate.arrival().await;
        gate.arrival().await;
        gate.open();
    };
    let answers = async {
        let (one, other) = tokio::join!(caller.say("One", false), caller.say("Other", true));
        one.complete();
        other.complete();
    };
    in_time(async { tokio::join!(answers, both) }).await;
    let used = remote.headers("tools/call", "mcp-session-id");
    assert_eq!(used.len(), 2);
    assert_ne!(used[0], used[1]);
    until(|| remote.ends() == 2).await;
}

/// The agent of a program can panic. Its connection still ends, and the caller gets a general text.
#[tokio::test]
async fn a_panic_ends_the_connection_too() {
    let remote = Remote::start().await;
    let agent = agent(Act::decide(|_| panic!("secret of the program")));
    let host = host_for(&agent).offer_toolboxes([remote.toolbox()]);
    let server = FoundryServer::from(hosted("sandbox-1")).with(host);
    let caller = Caller::of(server.unwrap()).as_user("user-1");
    let caller = caller.with_header(CALL_ID, "call-1");
    let reply = caller.say("How is the weather?", false).await;
    assert_eq!(reply.answer()["status"], "failed", "{reply:?}");
    assert!(!reply.body.contains("secret"), "{reply:?}");
    assert_eq!(remote.ends(), 1);
}

/// On your own machine all requests share a connection. It ends with the server.
#[tokio::test]
async fn a_shared_connection_ends_with_the_server() {
    let remote = Remote::start().await;
    let server = FoundryServer::from(local()).with(host(&remote.toolbox()));
    let (router, end) = server.unwrap().into_parts();
    let caller = Caller::of_router(router);
    for _ in 0..2 {
        caller.say("How is the weather?", false).await.complete();
    }
    assert_eq!(remote.http.calls("initialize").len(), 1);
    assert_eq!(remote.ends(), 0);
    in_time(end).await;
    assert_eq!(remote.ends(), 1);
}
