//! Wrong answers to the approvals of an agent that wait already.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, answer, say, tool};
use agent_framework_workflows::{AgentExecutor, WorkflowBuilder};
use serde_json::{Value, json};

use crate::stage::{Notes, Stage, Todo, stage};

const NAME: &str = "agent-backlog";

/// An agent that wants to call its tool two times. A person must allow each call.
fn host_for(calls: [&'static str; 2]) -> (Stage, FakeClient, Notes) {
    let wanted =
        calls.map(|key| Content::function_call(key, "lookup", json!({"key": key}).to_string()));
    let client = FakeClient::new([answer(wanted.to_vec()), say("done")]);
    let effects = Notes::default();
    let (model, kept) = (client.clone(), effects.clone());
    let host = stage(move || {
        let effects = kept.clone();
        let lookup = tool("lookup", &["key"], move |values| {
            effects.add(values["key"].clone());
            format!("value:{}", values["key"])
        });
        let agent = ChatAgent::builder(model.clone()).name("agent");
        let agent = agent.tools([lookup.needs_approval()]).build().unwrap();
        let node = AgentExecutor::new(Arc::new(agent)).id("agent");
        let node = node.build().unwrap();
        // One round for each turn of the agent.
        let build = WorkflowBuilder::new(&node).name(NAME).max_iterations(2);
        build.build().unwrap()
    });
    (host, client, effects)
}

async fn begin(host: &Stage) {
    let input = json!({"_durable_workflow_version": 2, "input": "go"});
    host.begin("dafx-agent-backlog", "root", None, &input).await;
}

fn approval(id: &str) -> Value {
    json!({"type": "function_approval_response", "id": id, "approved": true})
}

/// The ids of the answers in the last request to the agent.
fn delivered(host: &Stage) -> Vec<Value> {
    let asked = host.log().asked;
    let messages = asked.last().unwrap().1["contextMessages"].clone();
    let messages = messages.as_array().unwrap().iter();
    let contents = messages.flat_map(|message| message["contents"].as_array().unwrap().clone());
    contents.map(|content| content["id"].clone()).collect()
}

fn sorted(notes: &Notes) -> Vec<String> {
    let mut texts: Vec<String> = notes.all().iter().map(Value::to_string).collect();
    texts.sort();
    texts
}

/// The ids of the open questions in the order of the calls. They are new in each run, so nobody can know them before.
async fn asked<const N: usize>(host: &Stage) -> [String; N] {
    let open = host.questions(NAME).await;
    assert!(open.iter().all(|id| id.starts_with("af-call-")), "{open:?}");
    open.try_into().unwrap()
}

/// Many wrong answers to `a`, and then the right one. All wrong ones come in one turn of the run.
async fn check(wrong: &Value, count: usize, is_other_first: bool) {
    let order = if is_other_first {
        ["b", "a"]
    } else {
        ["a", "b"]
    };
    let (host, client, effects) = host_for(order);
    begin(&host).await;
    host.work().await;
    let ids: [String; 2] = asked(&host).await;
    let [a, b] = if is_other_first {
        [&ids[1], &ids[0]]
    } else {
        [&ids[0], &ids[1]]
    }
    .map(String::as_str);
    let mut early = Vec::new();
    if is_other_first {
        early.push((b, approval(b).to_string()));
    }
    early.extend((0..count).map(|_| (a, wrong.to_string())));
    host.events("root", &early).await;

    host.work().await;

    // The wrong ones are gone, and nothing ran.
    let open: &[&str] = if is_other_first { &[a] } else { &[a, b] };
    assert_eq!(host.questions(NAME).await, open, "{wrong}");
    assert_eq!((client.calls(), host.log().asked.len()), (1, 1));
    assert_eq!(effects.all(), [Value::Null; 0]);
    let shown = serde_json::to_string(&host.log().statuses).unwrap();
    assert!(!shown.contains("PRIVATE_REPLY"), "{shown}");

    host.events("root", &[(a, approval(a).to_string())]).await;
    if !is_other_first {
        assert_eq!(host.questions(NAME).await, [b]);
        assert_eq!(host.waiting(), []);
        assert_eq!(effects.all(), [Value::Null; 0]);
        host.events("root", &[(b, approval(b).to_string())]).await;
    }
    host.work().await;

    assert_eq!((client.calls(), host.log().asked.len()), (2, 2));
    assert_eq!(sorted(&effects), [r#""a""#, r#""b""#]);
    assert_eq!(delivered(&host), ids);
    assert_eq!(host.log().steps, []);
    let end = host.root(NAME).await;
    assert_eq!(end["runtimeStatus"], "Completed");
    assert!(end["output"].to_string().contains("done"), "{end}");
    assert_eq!(end["customStatus"].get("events"), None);
    let shown = host.state_of("root").unwrap().status;
    for _ in 0..2 {
        assert_eq!(host.cold("root").await, (1, shown.clone()));
    }
    assert_eq!((client.calls(), effects.all().len()), (2, 2));
}

#[tokio::test]
async fn test_native_agent_rejection_backlog_keeps_approvals_and_replays_without_execution() {
    let envelope = json!({"__type__": ["unloaded:Untrusted"], "private": "PRIVATE_REPLY"});
    for (wrong, count) in [
        (Value::Null, 1100),
        (approval("not-the-pending-approval"), 3),
        (envelope, 3),
    ] {
        for is_other_first in [false, true] {
            check(&wrong, count, is_other_first).await;
        }
    }
}

#[tokio::test]
async fn test_valid_agent_approval_batch_keeps_entity_only_schedule() {
    let (host, client, effects) = host_for(["a", "b"]);
    begin(&host).await;
    host.work().await;
    let [a, b] = asked(&host).await;

    assert_eq!(host.reply(NAME, &b, &approval(&b)).await, 200);
    assert_eq!(host.questions(NAME).await, [a.as_str()]);
    assert_eq!((client.calls(), effects.all().len()), (1, 0));
    let request = crate::stage::respond(NAME, "root", &a, approval(&a).to_string());
    assert_eq!(host.respond(NAME, &request).await.status, 200);
    let [Todo::Ask { entity, .. }] = &*host.waiting() else {
        panic!("only the agent has work");
    };
    assert_eq!(entity, "@dafx-agent-backlog-agent@root");
    host.work().await;

    assert_eq!((client.calls(), host.log().asked.len()), (2, 2));
    assert_eq!(sorted(&effects), [r#""a""#, r#""b""#]);
    assert_eq!(host.log().steps, []);
    assert_eq!(host.root(NAME).await["runtimeStatus"], "Completed");
}
