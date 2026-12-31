use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentExt as _, Tool};
use agent_framework_testkit::{FakeClient, tool};

use crate::support::{last, play};

#[tokio::test]
async fn create_ai_agent_shared_chat_client_does_not_leak_tools_between_agents() {
    let client = FakeClient::default();
    let with = |name: Option<&str>| {
        let tools: Vec<Tool> = name
            .map(|name| tool(name, &[], |_| "ok".to_owned()))
            .into_iter()
            .collect();
        ChatAgent::builder(client.clone())
            .tools(tools)
            .build()
            .unwrap()
    };
    let (one, two, none) = (with(Some("one")), with(Some("two")), with(None));
    for (agent, expected) in [
        (&one, &["one"][..]),
        (&two, &["two"]),
        (&none, &[]),
        (&one, &["one"]),
    ] {
        play(agent.run("Hi"), false).await.unwrap();
        let tools = last(&client).options.tools;
        let names: Vec<_> = tools.iter().map(Tool::name).collect();
        assert_eq!(names, expected);
    }
}
