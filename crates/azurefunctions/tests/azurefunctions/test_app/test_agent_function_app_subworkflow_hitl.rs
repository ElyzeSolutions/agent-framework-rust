//! The questions of workflows inside of others go through the routes of the outer one.

use agent_framework_durable::backend::RunPhase;
use serde_json::{Value, json};

use crate::stage::{
    Stage, child, echoing, inside_of, json_of, respond, stage, state, status, waiting,
};

/// `orders` with these runs. The first one has no other above it, and each next one belongs to the one that it names.
fn host(runs: impl IntoIterator<Item = (String, Option<String>, Value)>) -> Stage {
    let host = stage(echoing("orders"));
    host.show(runs.into_iter().map(|(id, parent, status)| {
        let mut state = state(&id, "dafx-orders", RunPhase::Running);
        state.parent = parent;
        state.status = Some(status);
        state
    }));
    host
}

fn parent() -> String {
    "parent".to_owned()
}

/// The ids of the open questions of `parent`, each with the last part of its address.
async fn questions(host: &Stage) -> Vec<String> {
    let reply = host.status("orders", &status("orders", "parent")).await;
    let (code, body) = json_of(&reply);
    assert_eq!(code, 200);
    let open = body["pendingHumanInputRequests"].as_array();
    let open = open.into_iter().flatten().map(|one| {
        let id = one["requestId"].as_str().unwrap();
        let url = format!("https://example.test/api/workflow/orders/respond/parent/{id}");
        assert_eq!(one["respondUrl"], url);
        id.to_owned()
    });
    open.collect()
}

/// Which run and which question get the answer. `None`: the status is 404.
async fn target(host: &Stage, question: &str) -> Option<(String, String)> {
    let answer = json!({"approved": true});
    let request = respond("orders", "parent", question, answer.to_string());
    let (code, body) = json_of(&host.respond("orders", &request).await);
    let raised = host.log().raised;
    if code == 404 {
        assert_eq!(raised.len(), 0);
        return None;
    }
    assert_eq!((code, &body["requestId"]), (200, &json!(question)));
    let (run, event, data) = raised.into_iter().next_back().unwrap();
    assert_eq!(data, answer);
    Some((run, event))
}

fn at(run: &str, question: &str) -> (String, String) {
    (run.to_owned(), question.to_owned())
}

/// `parent` with one run inside, and the id of the inner one.
fn one(status: Value) -> (Stage, String) {
    let below = child("parent", "sub", 0);
    let runs = [
        ("parent".to_owned(), None, inside_of("sub", &[&below])),
        (below.clone(), Some(parent()), status),
    ];
    (host(runs), below)
}

/// `parent`, `mid` and `leaf` inside of each other, and the id of the last one.
fn deep() -> (Stage, String) {
    let middle = child("parent", "mid", 0);
    let leaf = child(&middle, "leaf", 0);
    let runs = [
        ("parent".to_owned(), None, inside_of("mid", &[&middle])),
        (middle.clone(), Some(parent()), inside_of("leaf", &[&leaf])),
        (leaf.clone(), Some(middle), waiting("deep", "leaf_node")),
    ];
    (host(runs), leaf)
}

fn alone(status: Value) -> Stage {
    host([("parent".to_owned(), None, status)])
}

#[tokio::test]
async fn test_gather_returns_top_level_requests_unqualified() {
    assert_eq!(
        questions(&alone(waiting("top-1", "outer"))).await,
        ["top-1"]
    );
}

#[tokio::test]
async fn test_gather_qualifies_nested_requests() {
    let below = child("parent", "sub", 0);
    let mut own = waiting("top-1", "outer");
    own["subworkflows"] = json!({"sub": {"0": below}});
    let host = host([
        ("parent".to_owned(), None, own),
        (below, Some(parent()), waiting("inner-1", "inner")),
    ]);
    assert_eq!(questions(&host).await, ["top-1", "sub~0~inner-1"]);
}

#[tokio::test]
async fn test_gather_accumulates_deep_path() {
    assert_eq!(questions(&deep().0).await, ["mid~0~leaf~0~deep"]);
}

#[tokio::test]
async fn test_resolve_unqualified_targets_same_instance() {
    let host = alone(waiting("req-1", "gate"));
    assert_eq!(target(&host, "req-1").await, Some(at("parent", "req-1")));
}

#[tokio::test]
async fn test_resolve_qualified_targets_child_instance() {
    let (host, below) = one(waiting("req-9", "inner_node"));
    assert_eq!(
        target(&host, "sub~0~req-9").await,
        Some(at(&below, "req-9"))
    );
}

#[tokio::test]
async fn test_resolve_deeply_qualified_targets_leaf() {
    let (host, leaf) = deep();
    let found = target(&host, "mid~0~leaf~0~deep").await;
    assert_eq!(found, Some(at(&leaf, "deep")));
}

#[tokio::test]
async fn test_resolve_unknown_subworkflow_returns_none() {
    let host = alone(json!({"state": "running"}));
    assert_eq!(target(&host, "sub~0~req-9").await, None);
}

#[tokio::test]
async fn test_resolve_missing_instance_returns_none() {
    let below = child("parent", "sub", 0);
    let last = child(&below, "sub", 0);
    let runs = [
        ("parent".to_owned(), None, inside_of("sub", &[&below])),
        (below, Some(parent()), inside_of("sub", &[&last])),
    ];
    for depth in 0..=2 {
        let host = host(runs.iter().take(depth).cloned());
        let question = format!("{}approval", "sub~0~".repeat(depth));
        assert_eq!(target(&host, &question).await, None, "{depth}");
    }
}

#[tokio::test]
async fn test_respond_route_requires_existing_child_but_not_published_wait() {
    let below = child("parent", "sub", 0);
    let last = child(&below, "sub", 0);
    let runs = [
        ("parent".to_owned(), None, inside_of("sub", &[&below])),
        (below.clone(), Some(parent()), inside_of("sub", &[&last])),
        (last.clone(), Some(below.clone()), Value::Null),
    ];
    for (depth, id) in [(1, &below), (2, &last)] {
        let question = format!("{}approval", "sub~0~".repeat(depth));
        let mut present: Vec<_> = runs.iter().take(depth + 1).cloned().collect();
        // The last run has no word about its questions yet.
        present[depth].2 = Value::Null;
        let found = target(&host(present.clone()), &question).await;
        assert_eq!(found, Some(at(id, "approval")));

        present.pop();
        let request = respond("orders", "parent", &question, "true");
        let gone = host(present);
        let (code, body) = json_of(&gone.respond("orders", &request).await);
        assert_eq!(code, 404);
        assert_eq!(body, json!({"error": "Pending request not found"}));
        assert_eq!(gone.log().raised.len(), 0);
    }
}

#[tokio::test]
async fn test_multiple_children_of_one_executor_stay_addressable() {
    let (first, second) = (child("parent", "sub", 0), child("parent", "sub", 1));
    let host = host([
        (
            "parent".to_owned(),
            None,
            inside_of("sub", &[&first, &second]),
        ),
        (first, Some(parent()), waiting("r1", "a")),
        (second.clone(), Some(parent()), waiting("r2", "b")),
    ]);
    assert_eq!(questions(&host).await, ["sub~0~r1", "sub~1~r2"]);
    assert_eq!(target(&host, "sub~1~r2").await, Some(at(&second, "r2")));
}

#[tokio::test]
async fn test_nested_double_colon_leaf_round_trips() {
    let (host, below) = one(waiting("auto::0", "fn"));
    assert_eq!(questions(&host).await, ["sub~0~auto::0"]);
    assert_eq!(
        target(&host, "sub~0~auto::0").await,
        Some(at(&below, "auto::0"))
    );
}

#[tokio::test]
async fn test_top_level_double_colon_leaf_is_not_nested() {
    let host = alone(waiting("auto::0", "fn"));
    assert_eq!(
        target(&host, "auto::0").await,
        Some(at("parent", "auto::0"))
    );
}
