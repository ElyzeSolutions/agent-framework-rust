//! Lists that load again and say something else.

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;

use crate::settle;
use crate::support::fake::{FakeServer, prompt, tool};
use crate::support::names;

#[tokio::test]
async fn a_server_that_comes_back_without_prompts_has_no_prompts() {
    let fake = FakeServer::new();
    let fake = fake.with_tools([tool("a")]).with_prompts([prompt("p")]);
    let server = fake.server();
    let values = Values::new();
    let tools = server.tools(&values, None).await.unwrap();
    assert_eq!(names(&tools), ["a", "p"]);
    fake.change_facts(|facts| facts.prompts = false);
    fake.drop_links();
    let call = server.call_tool("a", JsonMap::new(), &values).await;
    call.unwrap();
    settle().await;
    let tools = server.tools(&values, None).await.unwrap();
    assert_eq!(names(&tools), ["a"]);
}

#[tokio::test]
async fn a_prompt_can_become_a_tool_with_the_same_name() {
    let fake = FakeServer::new();
    let fake = fake.with_tools([tool("a")]).with_prompts([prompt("b")]);
    let server = fake.server();
    let values = Values::new();
    let before = server.tools(&values, None).await.unwrap();
    assert_eq!(names(&before), ["a", "b"]);
    fake.set_tools([tool("a"), tool("b")]);
    fake.set_prompts([]);
    server.reload(&values).await.unwrap();
    let after = server.tools(&values, None).await.unwrap();
    assert_eq!(names(&after), ["a", "b"]);
}
