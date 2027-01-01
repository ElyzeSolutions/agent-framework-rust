//! Tasks in the state store of the service.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{HttpStateStores, MemoryStateStores};
use agent_framework_testkit::{Act, ActingAgent, FakeTransport, HttpReply, Logs, text_updates};
use serde_json::{Value, json};

use super::container;
use crate::support::stores::Recording;
use crate::support::{beside, state, text};

fn has_state(value: &JsonMap, state: &str) -> bool {
    value
        .get("task")
        .is_some_and(|task| task["status"]["state"] == state)
}

/// A service whose pages lead back to each other would keep the server busy forever.
#[tokio::test]
async fn a_list_ends_when_its_pages_come_again() {
    let store = FakeTransport::new().reply(HttpReply::json(&json!({"id": "x"})));
    let service = ["a", "b", "a", "b"].into_iter().fold(store, |store, next| {
        store.reply(HttpReply::json(
            &json!({"data": [], "has_more": true, "last_id": next}),
        ))
    });
    let service = service.otherwise(HttpReply::json(&json!({"data": []})));
    let stores = HttpStateStores::new(Arc::new(service.clone()));
    let caller = container(ActingAgent::saying("ok"), &stores);
    let page = caller.result("ListTasks", json!({})).await;
    assert_eq!(page["nextPageToken"].as_str().unwrap_or_default(), "");
    let sent = service.sent();
    let pages = sent
        .iter()
        .filter(|request| request.path.contains("items:keys"));
    assert_eq!(pages.count(), 3);
}

#[tokio::test]
async fn a_list_has_each_task_one_time() {
    let caller = container(ActingAgent::saying("ok"), &MemoryStateStores::new());
    let first = caller.send(text("hello")).await;
    let mut known = BTreeSet::from([first["id"].to_string()]);
    for _ in 0..6 {
        known.insert(caller.send(text("hello")).await["id"].to_string());
    }
    let mut listed = Vec::new();
    let mut token = String::new();
    loop {
        let params = json!({"pageSize": 3, "pageToken": token, "historyLength": 0});
        let page = caller.result("ListTasks", params).await;
        let tasks = page["tasks"].as_array().unwrap();
        assert!(tasks.len() <= 3);
        listed.extend(tasks.iter().map(|task| {
            let history = task["history"].as_array();
            assert!(history.is_none_or(Vec::is_empty), "{task}");
            task["id"].to_string()
        }));
        token = page["nextPageToken"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if token.is_empty() {
            break;
        }
    }
    assert_eq!(listed.len(), 7);
    assert_eq!(listed.into_iter().collect::<BTreeSet<_>>(), known);
    caller.send(beside(&first, text("more"))).await;
    let of_one = json!({"contextId": first["contextId"]});
    let of_one = caller.result("ListTasks", of_one).await;
    assert_eq!(of_one["tasks"].as_array().unwrap().len(), 2);
    let failed = json!({"status": "TASK_STATE_FAILED"});
    let failed = caller.result("ListTasks", failed).await;
    assert_eq!(failed["tasks"], json!([]));
    let wrong = json!({"pageToken": "x.y"});
    assert_eq!(caller.error("ListTasks", wrong).await.0, -32602);
}

/// Without a saved start the run does not begin, and nobody learns why.
#[tokio::test]
async fn a_store_that_fails_stops_the_run() {
    let logs = Logs::start();
    let store = Recording::default();
    store.fail_put(|_, value| has_state(value, "TASK_STATE_WORKING"));
    let agent = ActingAgent::saying("ok");
    let caller = container(agent.clone(), &store);
    let answer = caller
        .call("SendMessage", json!({"message": text("hello")}))
        .await;
    assert!(!answer.to_string().contains("secret"), "{answer}");
    assert_eq!(agent.requests().len(), 0);
    assert!(
        logs.texts()
            .iter()
            .any(|line| line.contains("could not write"))
    );
}

/// The store breaks in the middle of the answer. Then the agent does not go on for nobody, and the session has its work.
#[tokio::test]
async fn a_store_that_breaks_later_ends_the_run() {
    let store = Recording::default();
    let agent = ActingAgent::new(Act::Wait(text_updates("m1", &["partial"])));
    store.fail_put(|_, value| {
        let artifacts = value.get("task").and_then(|task| task.get("artifacts"));
        artifacts.is_some_and(Value::is_array)
    });
    let caller = container(agent.clone(), &store);
    let task = caller.begin(text("hello")).await;
    crate::support::sessions::until(|| agent.requests().len() == 1).await;
    agent.until_open(0).await;
    let stored = caller.get(&task).await;
    assert_eq!(state(&stored), "TASK_STATE_WORKING");
    // The task is stuck, but the conversation is not.
    store.fail_put(|_, _| false);
    agent_framework_testkit::in_time(async {
        while caller
            .call(
                "SendMessage",
                crate::support::at_once(&beside(&task, text("again"))),
            )
            .await
            .get("error")
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    agent.until_open(1).await;
}
