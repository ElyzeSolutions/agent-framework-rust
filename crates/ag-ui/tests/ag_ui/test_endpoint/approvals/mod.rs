//! Tools that wait for a person.

mod answers;
mod batches;
mod blocked;
mod forged;
mod hosted;
mod legacy;
mod namespaces;
mod policy;
mod queue;
mod reused_ids;
mod stored;
mod surfaces;

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, ApprovalId, ApprovalOwner, NewApproval, SnapshotStore,
};
use agent_framework_agent::ChatAgent;
use agent_framework_core::Tool;
use agent_framework_testkit::{FakeClient, Reply};

use crate::support::*;

/// `require_confirmation=False`
fn unconfirmed() -> AgUiOptions {
    AgUiOptions::new().confirm(false)
}

/// `_build_weather_approval_endpoint`: the agent has asked if it may look at the weather in Seattle.
struct Weather {
    talk: Talk,
    ran: Ran,
    client: FakeClient,
    /// Another agent can take the place of this one.
    agent: Changing,
}

const WEATHER: &str = "call_get_weather";

fn weather_call() -> Value {
    call_with_id(WEATHER, "get_weather", WEATHER, json!({"city": "Seattle"}))
}

fn weather_tool(ran: &Ran) -> Tool {
    ran.guarded("get_weather", &["city"], "Sunny in")
}

async fn weather() -> Weather {
    weather_with(|agent| Talk::new(AgUiAgent::new(agent), "thread-weather")).await
}

async fn weather_with(open: impl FnOnce(Changing) -> Talk) -> Weather {
    weather_then(says("Done."), open).await
}

/// The same with a store. After the answer, the model says this.
async fn weather_in(store: impl SnapshotStore + 'static, next: Reply) -> Weather {
    let options = AgUiOptions::new().snapshots(store);
    let open = |agent| Talk::scoped(AgUiAgent::with_options(agent, options), "thread-weather");
    weather_then(next, open).await
}

async fn weather_then(next: Reply, open: impl FnOnce(Changing) -> Talk) -> Weather {
    let ran = Ran::new();
    let client = FakeClient::new([reply(&[json!([weather_call()])]), next]);
    let agent = Changing::new(chat_agent(&client, weather_tool(&ran)));
    let talk = open(agent.clone());
    let questions = talk.ask("What is the weather?").await;
    assert_eq!(each(&questions, "id"), json!([WEATHER]));
    Weather {
        talk,
        ran,
        client,
        agent,
    }
}

/// The agent runs no tools at all.
fn without_calls(client: &FakeClient, tools: Vec<Tool>) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone())
        .name("test_agent")
        .tools(tools)
        .tool_loop(|config| config.is_enabled = false);
    agent.build().expect("an agent")
}

/// The server asked this before. `(id of the question, id of the call, tool, arguments)`
fn asked(agent: &AgUiAgent, thread: &str, question: (&str, &str, &str, &str)) -> ApprovalId {
    let (id, call_id, name, arguments) = question;
    let place = at(&format!("{SCOPE}/{thread}"));
    let question = NewApproval::new(ApprovalOwner::Local, place, id, call_id, name, arguments);
    agent.approvals().ask(question).expect("a question").id
}
