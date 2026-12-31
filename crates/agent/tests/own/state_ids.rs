//! What an agent remembers outside of the session, also when another agent holds it.

use std::sync::Arc;

use agent_framework_agent::{AgentClient, AgentTool, ChatAgent, FilteredProvider, ProvidedAgent};
use agent_framework_core::{Agent, ContextProvider, Session, StateId, Tool};
use agent_framework_testkit::{ActingAgent, FakeClient};

fn chat() -> ChatAgent {
    ChatAgent::builder(FakeClient::default()).build().unwrap()
}

fn tool(agent: &ActingAgent) -> Tool {
    AgentTool::new(agent.clone()).name("ask").build().unwrap()
}

/// Starts an agent.
struct Starts(ActingAgent);

impl ContextProvider for Starts {
    fn id(&self) -> &'static str {
        "starts"
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.0.state_ids()
    }
}

#[test]
fn a_chat_agent_names_the_memory_behind_each_of_its_parts() {
    let inner = ActingAgent::saying("ok").remembering();
    let known = inner.state_ids();
    let builder = || ChatAgent::builder(FakeClient::default());
    let filtered = FilteredProvider::new(Starts(inner.clone())).unwrap();
    let client = AgentClient::new(inner.clone());
    let changed = builder().tools(tool(&inner)).build().unwrap();
    let agents = [
        builder().tools(tool(&inner)).build(),
        builder().tools(tool(&inner).needs_approval()).build(),
        builder().provider(Starts(inner.clone())).build(),
        builder().provider(filtered).build(),
        ChatAgent::builder(client).build(),
        // A model client of an agent that has such a tool.
        ChatAgent::builder(changed.as_client()).build(),
        changed.to_builder().name("other").build(),
    ];
    for (place, agent) in agents.into_iter().enumerate() {
        let agent = agent.unwrap();
        assert_eq!(agent.state_ids(), known, "{place}");
        assert!(agent.keeps_state(), "{place}");
        // Two levels are no difference.
        let outer = AgentTool::new(agent).name("outer").build().unwrap();
        let outer = builder().tools(outer).build().unwrap();
        assert_eq!(outer.state_ids(), known, "{place}");
    }
}

#[test]
fn a_wrapper_names_its_providers_too() {
    let inner = ActingAgent::saying("ok").remembering();
    let starts = || Arc::new(Starts(inner.clone())) as Arc<dyn ContextProvider>;
    let provided = ProvidedAgent::new(Arc::new(chat()), vec![starts()]).unwrap();
    assert_eq!(provided.state_ids(), inner.state_ids());
    assert!(provided.keeps_state());
}

/// Each request of such a client goes on with the same conversation.
#[test]
fn an_agent_with_a_client_of_one_conversation_is_for_one_person() {
    let free = ChatAgent::builder(chat().as_client()).build().unwrap();
    assert!(!free.keeps_state());
    let bound = chat().as_client().with_session(Session::new());
    let [one, two] = [(); 2].map(|()| ChatAgent::builder(bound.clone()).build().unwrap());
    assert!(one.keeps_state());
    assert_eq!(one.state_ids(), two.state_ids());
}

#[test]
fn an_agent_with_harmless_parts_serves_everybody() {
    let inner = ActingAgent::saying("ok");
    let builder = ChatAgent::builder(FakeClient::default()).tools(tool(&inner));
    let agent = builder.provider(Starts(inner)).build().unwrap();
    assert!(!agent.keeps_state());
}
