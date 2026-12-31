//! A program that knows only the front package, and the packages of the workspace.
#![cfg(test)]

mod packages;

use agent_framework::{AgentExt, ChatAgent, Content, Result, Session, Tool};
use agent_framework_testkit::{FakeClient, answer, say};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
struct Place {
    city: String,
}

#[tokio::test]
async fn one_dependency_is_enough_for_an_agent_with_a_tool() -> Result<()> {
    let weather = Tool::new("get_weather", "Get the weather.", async |place: Place| {
        format!("sunny in {}", place.city)
    });
    let call = Content::function_call("call-1", "get_weather", r#"{"city":"Basel"}"#);
    let client = FakeClient::new([answer(vec![call]), say("Take no umbrella.")]);
    let agent = ChatAgent::builder(client.clone())
        .tools([weather])
        .build()?;
    let session = Session::new();
    let answer = agent.run("Do I need one?").session(&session).await?;
    assert_eq!(answer.text(), "Take no umbrella.");
    assert_eq!(client.calls(), 2);
    Ok(())
}
