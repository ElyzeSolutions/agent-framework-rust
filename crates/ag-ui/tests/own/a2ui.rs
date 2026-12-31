//! Surfaces: what the Python tests do not look at.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{A2ui, A2uiAgent, check_a2ui_components};
use agent_framework_core::types::{ContentKind, ErrorKind};
use agent_framework_core::{Agent, RunRequest, StopToken};
use agent_framework_testkit::{FakeClient, Reply, in_time};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use crate::support::{NO_TOOLS, as_json, calls, chat_agent, items, object, says};

fn paint(components: &Value) -> Reply {
    calls(
        "render_a2ui",
        "r1",
        json!({"surfaceId": "s1", "components": components}),
    )
}

fn card(id: &str) -> Value {
    json!([{"id": id, "component": "Card"}])
}

/// An agent that wants these surfaces, one after the other.
fn agent(wishes: &[Value], settings: A2ui) -> A2uiAgent {
    let wishes = wishes.iter().enumerate();
    let mut turns: Vec<Reply> = wishes
        .map(|(place, wish)| calls("generate_a2ui", &format!("g{place}"), wish.clone()))
        .collect();
    turns.push(says("Done."));
    let planner = FakeClient::new(turns);
    A2uiAgent::new(Arc::new(chat_agent(&planner, NO_TOOLS)), settings)
}

/// The text of the result of each call for a surface.
async fn results(agent: &A2uiAgent) -> Vec<Value> {
    let mut stream = agent.respond(RunRequest::new("make a card"));
    in_time(async {
        let mut found = Vec::new();
        while let Some(update) = stream.next().await {
            for content in update.unwrap().contents {
                if let ContentKind::FunctionResult(result) = &content.kind
                    && result.call_id.starts_with('g')
                {
                    found.push(serde_json::from_str(result.text()).unwrap());
                }
            }
        }
        found
    })
    .await
}

/// The program hears about each try, and its panic does not end the run.
#[tokio::test]
async fn the_program_hears_about_each_try() {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&heard);
    let designer = FakeClient::new([paint(&card("x")), paint(&card("root"))]);
    let settings = A2ui::new(Arc::new(designer)).on_attempt(move |attempt| {
        let codes: Vec<_> = attempt.problems.iter().map(|it| it.code).collect();
        log.lock()
            .unwrap()
            .push((attempt.number, attempt.is_right, codes));
        assert!(attempt.is_right, "a mistake of the program");
    });
    let results = results(&agent(&[json!({})], settings)).await;
    assert!(results[0]["a2ui_operations"].is_array());
    let heard = heard.lock().unwrap();
    assert_eq!(*heard, [(1, false, vec!["no_root"]), (2, true, vec![])]);
}

/// The model can change a surface that it made some moments before in the same run.
#[tokio::test]
async fn a_surface_of_the_same_run_can_change() {
    let designer = FakeClient::new([paint(&card("root")), paint(&card("root"))]);
    let change = json!({"intent": "update", "target_surface_id": "s1", "changes": "larger"});
    let agent = agent(
        &[json!({"intent": "create"}), change],
        A2ui::new(Arc::new(designer)),
    );
    let results = results(&agent).await;
    let creates = |result: &Value| {
        items(&result["a2ui_operations"]).any(|it| it.get("createSurface").is_some())
    };
    assert_eq!(results.len(), 2);
    assert!(creates(&results[0]) && !creates(&results[1]), "{results:?}");
}

/// Somebody stops the run while the second model works.
#[tokio::test]
async fn a_stopped_run_makes_no_surface() {
    let stop = StopToken::new();
    let token = stop.clone();
    let designer = FakeClient::new([Reply::decide(move |_| {
        token.stop("enough");
        paint(&card("x"))
    })]);
    let settings = A2ui::new(Arc::new(designer.clone()));
    let mut request = RunRequest::new("make a card");
    request.stop = stop;
    let mut stream = agent(&[json!({})], settings).respond(request);
    let error = in_time(async {
        let mut error = None;
        while let Some(update) = stream.next().await {
            error = update.err().or(error);
        }
        match error {
            Some(error) => Some(error),
            None => stream.finish().await.err(),
        }
    })
    .await;
    assert_eq!(error.expect("the run stopped").kind(), ErrorKind::Cancelled);
    assert_eq!(designer.calls(), 1);
}

/// Components in a circle, and a very long chain, do not hurt the server.
#[test]
fn hostile_components_are_only_mistakes() {
    let circle = json!([
        {"id": "root", "component": "Card", "child": "a"},
        {"id": "a", "component": "Card", "child": "root"},
    ]);
    let codes = |components: &Value| -> Vec<Value> {
        let components: Vec<Value> = items(components).cloned().collect();
        let problems = check_a2ui_components(&components, &object(&json!({})), None);
        items(&as_json(problems))
            .map(|it| it["code"].clone())
            .collect()
    };
    assert_ne!(codes(&circle), [""; 0]);

    let last = 50_000;
    let chain: Value = (0..=last)
        .map(|place| {
            let id = if place == 0 {
                "root".to_owned()
            } else {
                format!("c{place}")
            };
            let mut part = json!({"id": id, "component": "Card"});
            if place < last {
                part["child"] = json!(format!("c{}", place + 1));
            }
            part
        })
        .collect();
    assert_eq!(codes(&chain), [json!(null); 0]);
}
