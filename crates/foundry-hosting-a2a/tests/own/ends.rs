//! A turn that ends in another way than the agent wants.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting::{
    AgentSource, HostConfig, InvalidHostedRequest, MemoryStateStores,
};
use agent_framework_foundry_hosting_a2a::{A2AHost, HostedA2ARequest};
use agent_framework_testkit::{Act, ScriptedAgent, in_time, text_updates};
use serde_json::json;

use super::container;
use crate::support::server::Site;
use crate::support::sessions::Sessions;
use crate::support::{
    Caller, answer, at_once, beside, card, host, local, state, status_parts, text,
};

const FAILED: &str = "The agent could not complete the request.";

#[tokio::test]
async fn an_agent_that_panics_is_a_failure_and_frees_its_conversation() {
    let agent = ScriptedAgent::new(Act::Panic).then(Act::say("ok"));
    let caller = container(agent, &MemoryStateStores::new());
    let task = caller.send(text("hello")).await;
    assert_eq!(state(&task), "TASK_STATE_FAILED");
    assert_eq!(status_parts(&task), [json!({"text": FAILED})]);
    let next = caller.send(beside(&task, text("hello"))).await;
    assert_eq!(state(&next), "TASK_STATE_COMPLETED");
    // The agent gave no parts, only the whole answer.
    assert_eq!(answer(&next), ["ok"]);
}

/// The caller goes away in the middle. Its task goes on, and it finds the answer later.
#[tokio::test]
async fn a_task_goes_on_without_its_caller() {
    let go = Arc::new(tokio::sync::Semaphore::new(0));
    let last = Act::Stream(text_updates("m1", &["done"]));
    let act = Act::Gate(Vec::new(), Arc::clone(&go), Box::new(last));
    let agent = ScriptedAgent::new(act);
    let caller = container(agent.clone(), &MemoryStateStores::new());
    let leaving = {
        let caller = caller.clone();
        tokio::spawn(async move { caller.stream(text("hello")).await })
    };
    agent.until_open(1).await;
    leaving.abort();
    let _ = leaving.await;
    let listed = caller.result("ListTasks", json!({})).await;
    let task = listed["tasks"][0].clone();
    go.add_permits(1);
    let done = caller.until_state(&task, "TASK_STATE_COMPLETED").await;
    assert_eq!(answer(&done), ["done"]);
}

/// The service stops the container while an agent works.
#[tokio::test]
async fn the_end_of_the_server_saves_the_open_tasks() {
    let agent = ScriptedAgent::new(Act::Wait(text_updates("m1", &["partial"])));
    let (stores, sessions) = (MemoryStateStores::new(), Sessions::default());
    let host = host(agent.clone()).state(Arc::new(stores.clone()));
    let config = HostConfig {
        shutdown_timeout: Duration::from_millis(300),
        ..local()
    };
    let site = Site::start(host.sessions(Arc::new(sessions.clone())), config).await;
    let started = site.result("SendMessage", &at_once(&text("hi"))).await;
    agent.until_open(1).await;
    site.end();
    in_time(site.serving).await.unwrap().unwrap();
    assert_eq!(agent.open_runs(), 0);
    assert_eq!(sessions.saved().len(), 1);
    let agent = ScriptedAgent::saying("unused");
    let next = Caller::local(crate::support::host(agent).state(Arc::new(stores)));
    let task = next.get(&started["task"]).await;
    assert_eq!(state(&task), "TASK_STATE_FAILED");
    assert_eq!(status_parts(&task), [json!({"text": FAILED})]);
}

/// The function that makes the agent can say something to the caller. All other errors stay inside.
#[tokio::test]
async fn only_a_refusal_of_the_program_goes_to_the_caller() {
    let refusal: Error = InvalidHostedRequest::new("Name a project first.").into();
    let secret = Error::new(ErrorKind::Agent, "a secret");
    for (error, expected) in [(refusal, "Name a project first."), (secret, FAILED)] {
        let source = AgentSource::from_factory(move |_: Arc<HostedA2ARequest>| {
            std::future::ready(Err::<ScriptedAgent, _>(error.clone()))
        });
        let host = A2AHost::new(source, card()).sessions(Arc::new(Sessions::default()));
        let task = Caller::local(host).send(text("hello")).await;
        assert_eq!(state(&task), "TASK_STATE_FAILED");
        assert_eq!(status_parts(&task), [json!({"text": expected})]);
    }
}

/// The function sees who asks and what the task waited for.
#[tokio::test]
async fn the_program_sees_the_request() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let source = {
        let seen = Arc::clone(&seen);
        AgentSource::from_factory(move |request: Arc<HostedA2ARequest>| {
            assert!(!format!("{request:?}").contains("hello"));
            seen.lock().unwrap().push(request);
            std::future::ready(Ok(ScriptedAgent::saying("ok")))
        })
    };
    let host = A2AHost::new(source, card()).state(Arc::new(MemoryStateStores::new()));
    let task = Caller::hosted(host).send(text("hello")).await;
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].task_id, task["id"].as_str().unwrap());
    assert_eq!(seen[0].context_id, task["contextId"].as_str().unwrap());
    assert_eq!(seen[0].context.user_id.as_deref(), Some("user-1"));
    assert_eq!(seen[0].message.parts[0].as_text(), Some("hello"));
    assert_eq!(seen[0].task, None);
}
