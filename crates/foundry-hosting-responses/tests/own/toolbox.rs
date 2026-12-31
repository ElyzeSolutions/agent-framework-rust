//! The connections of the toolboxes that a host knows.

use agent_framework_agent::ChatAgent;
use agent_framework_foundry::FoundryToolbox;
use agent_framework_foundry::toolbox::ToolboxSet;
use agent_framework_foundry_hosting::FoundryServer;
use agent_framework_foundry_hosting_responses::ResponsesHost;
use agent_framework_testkit::{FakeClient, answer, in_time, say};
use serde_json::json;

use crate::support::models::shared;
use crate::support::sessions::until;
use crate::support::{Caller, call, host_of, hosted, local};
use crate::toolboxes::{CALL_ID, Remote};

/// A host for an agent that asks for the weather in each of two answers.
fn host(toolbox: &FoundryToolbox) -> ResponsesHost {
    let asks = |id: &str| answer(vec![call(id, "get_weather", json!("{}"))]);
    let replies = [asks("call-a"), say("Sunny."), asks("call-b"), say("Sunny.")];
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
