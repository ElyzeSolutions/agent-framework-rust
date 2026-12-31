//! `core/tests/workflow/test_workflow_kwargs.py`

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Turn};
use agent_framework_orchestrations::{
    GroupChatBuilder, GroupChatState, HandoffBuilder, MagenticBuilder, MagenticContext,
    MagenticManager, MagenticProgressLedger,
};
use agent_framework_testkit::{FakeClient, ScriptedAgent, in_time, say};
use agent_framework_workflows::{BoxError, Context, RunValues, Workflow};
use serde_json::json;

/// Asks `agent1` until it answered this number of times.
#[derive(Clone)]
struct Manager(usize);

type Answer<'a, T> = BoxFuture<'a, Result<T, BoxError>>;

fn now<'a, T: Send + 'a>(value: T) -> Answer<'a, T> {
    Box::pin(std::future::ready(Ok(value)))
}

impl MagenticManager for Manager {
    fn plan<'a>(&'a self, _: MagenticContext, _: &'a Context) -> Answer<'a, Message> {
        now(Message::assistant("Plan"))
    }

    fn replan<'a>(&'a self, _: MagenticContext, _: &'a Context) -> Answer<'a, Message> {
        now(Message::assistant("Replan"))
    }

    fn create_progress_ledger<'a>(
        &'a self,
        task: MagenticContext,
        _: &'a Context,
    ) -> Answer<'a, MagenticProgressLedger> {
        now(if task.round_count > self.0 {
            MagenticProgressLedger::satisfied()
        } else {
            MagenticProgressLedger::speak("agent1", "go")
        })
    }

    fn prepare_final_answer<'a>(
        &'a self,
        _: MagenticContext,
        _: &'a Context,
    ) -> Answer<'a, Message> {
        now(Message::assistant("Final answer"))
    }
}

async fn run(workflow: &Workflow, name: &str, value: &str) {
    let values = RunValues::new().with(name, value);
    let run = workflow.run("test task".to_owned()).values(values);
    in_time(run).await.unwrap();
}

#[tokio::test]
async fn test_groupchat_kwargs_flow_to_agents() {
    let agents = ["chat1", "chat2"].map(|name| ScriptedAgent::saying(name, "done"));
    let select = |state: GroupChatState| {
        let name = state.participants[state.current_round % 2].name.clone();
        std::future::ready(Ok(name))
    };
    let builder = GroupChatBuilder::new(&agents).select(select).max_rounds(2);
    run(&builder.build().unwrap(), "session_id", "group123").await;
    for agent in agents {
        let requests = agent.requests();
        assert_eq!(requests.len(), 1);
        let given = json!(requests[0].values.all_json());
        assert_eq!(given, json!({"session_id": "group123"}));
    }
}

/// In Python no agent runs in this test. Here one runs, so the test sees the values.
#[tokio::test]
async fn test_magentic_kwargs_flow_to_agents() {
    let agent = ScriptedAgent::saying("agent1", "done");
    let builder = MagenticBuilder::new([&agent]).manager(|| Manager(1));
    run(&builder.build().unwrap(), "session_id", "magentic123").await;
    let requests = agent.requests();
    assert_eq!(requests.len(), 1);
    let given = json!(requests[0].values.all_json());
    assert_eq!(given, json!({"session_id": "magentic123"}));
}

#[tokio::test]
async fn test_magentic_kwargs_stored_in_state() {
    let agent = ScriptedAgent::saying("agent1", "done");
    let builder = MagenticBuilder::new([&agent]).manager(|| Manager(0));
    run(&builder.build().unwrap(), "magentic_key", "magentic_value").await;
    assert_eq!(agent.runs(), 0);
}

/// Remembers the values of each run.
struct Values(Arc<Mutex<Vec<JsonMap>>>);

impl ContextProvider for Values {
    fn id(&self) -> &'static str {
        "values"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(turn.values.all_json().clone());
        Box::pin(std::future::ready(Ok(())))
    }
}

/// Python expects a failure here, because its agents do not get the values yet.
#[tokio::test]
async fn test_handoff_kwargs_flow_to_agents() {
    let seen = Arc::default();
    let client = FakeClient::new([say("response")]);
    let agent = |name: &str| {
        let agent = ChatAgent::builder(client.clone()).id(name).name(name);
        let agent = agent.provider(Values(Arc::clone(&seen)));
        agent.save_each_call(true).build().unwrap()
    };
    let agents = [agent("coordinator"), agent("specialist")];
    let builder = HandoffBuilder::new(&agents).start_agent("coordinator");
    run(&builder.build().unwrap(), "session_id", "handoff123").await;
    let seen = seen.lock().unwrap();
    assert_eq!(json!(*seen), json!([{"session_id": "handoff123"}]));
}
