mod filters;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, Instructions};
use agent_framework_testkit::{FakeClient, tool};

use crate::support::{Probe, Seen, last, play, sent};

fn with_fact(client: &FakeClient) -> ChatAgentBuilder {
    let facts = Probe::new("facts", &Seen::default(), |turn| {
        turn.add_messages("facts", [Message::system("fact")]);
    });
    ChatAgent::builder(client.clone()).provider(facts)
}

#[tokio::test]
async fn provide_ai_context_async_preserves_instructions_and_tools_async() {
    let client = FakeClient::default();
    let own = tool("own", &[], |_| "ok".to_owned());
    let agent = with_fact(&client).instructions("Be kind.").tools(&own);
    play(agent.build().unwrap().run("Hi"), false).await.unwrap();
    let options = last(&client).options;
    let instructions = Instructions::Text("Be kind.".to_owned());
    assert_eq!(options.instructions, Some(instructions));
    assert!(options.tools.len() == 1 && options.tools[0].is_same(&own));
    assert_eq!(sent(&client), ["fact", "Hi"]);
}

#[tokio::test]
async fn provide_ai_context_async_preserves_null_instructions_and_tools_async() {
    let client = FakeClient::default();
    let agent = with_fact(&client).build().unwrap();
    play(agent.run("Hi"), false).await.unwrap();
    let options = last(&client).options;
    assert_eq!(options.instructions, None);
    assert_eq!(options.tools.len(), 0);
    assert_eq!(sent(&client), ["fact", "Hi"]);
}
