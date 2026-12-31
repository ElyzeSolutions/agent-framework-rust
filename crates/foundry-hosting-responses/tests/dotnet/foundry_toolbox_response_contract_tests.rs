//! `FoundryToolboxResponseContractTests.cs`: a tool of a toolbox never takes the place of a tool of the agent.

use agent_framework_agent::ChatAgent;
use agent_framework_testkit::{FakeClient, say, tool};

use crate::boxes::{calling, host_with};
use crate::support::Caller;
use crate::toolboxes::Remote;

#[tokio::test]
async fn response_handler_toolbox_function_name_collides_with_local_function_rejects_request_async()
{
    let remote = Remote::start().await;
    let client = FakeClient::new([say("unused")]);
    let own = tool("get_weather", &["city"], |_| "Rain".to_owned());
    let agent = ChatAgent::builder(client.clone()).tools(own.clone());
    let caller = Caller::local(host_with(agent.build().unwrap(), [remote.toolbox()]));
    calling(&caller, "call-a")
        .say("What is the weather?", false)
        .await
        .failure();
    assert_eq!((client.calls(), own.call_count()), (0, 0));
    assert!(remote.http.calls("tools/call").is_empty());
    assert_eq!(remote.ends(), 1);
}
