mod additions;

use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentExt as _, ChatOptions, Tool};
use agent_framework_testkit::{FakeClient, tool};

use crate::support::{Probe, Seen, last, play};

fn named(name: &str) -> Tool {
    tool(name, &[], |_| "ok".to_owned())
}

async fn run_three_times(is_streamed: bool) {
    let client = FakeClient::default();
    let provider = Probe::new("tools", &Seen::default(), |turn| {
        turn.add_tool(named("provided"));
    });
    let agent = ChatAgent::builder(client.clone()).provider(provider);
    let agent = agent.build().unwrap();
    let options = ChatOptions {
        tools: vec![named("shared")],
        ..ChatOptions::default()
    };
    for _ in 0..3 {
        let run = agent.run("Hi").options(options.clone());
        play(run, is_streamed).await.unwrap();
        let tools = last(&client).options.tools;
        let mut names: Vec<_> = tools.iter().map(Tool::name).collect();
        names.sort_unstable();
        assert_eq!(names, ["provided", "shared"]);
    }
}

#[tokio::test]
async fn get_response_async_shared_options_provider_tools_do_not_accumulate_across_calls_async() {
    run_three_times(false).await;
}

#[tokio::test]
async fn get_streaming_response_async_shared_options_provider_tools_do_not_accumulate_across_calls_async()
 {
    run_three_times(true).await;
}
