use super::*;

fn question(id: usize, value: &Value) -> Value {
    json!({
        "type": "request_info", "request_id": id.to_string(), "source_executor_id": "gate",
        "data": {"type": "json", "value": value}, "response_type": "json",
    })
}

fn fitted(status: &Value) -> Value {
    let mut answer = OrchestratorResponse {
        custom_status: Some(status.to_string()),
        ..OrchestratorResponse::default()
    };
    fit(&mut answer);
    let text = answer.custom_status.unwrap();
    assert!(units(&text) <= 8_192, "{}", units(&text));
    serde_json::from_str(&text).unwrap()
}

#[test]
fn a_status_that_fits_stays_as_it_is() {
    let status =
        json!({"state": "running", "pending_requests": [question(1, &json!("ä".repeat(5_000)))]});
    assert_eq!(fitted(&status), status);
}

#[test]
fn only_the_largest_questions_lose_their_content() {
    // One of these signs has two units.
    let large = json!("🙂".repeat(5_000));
    let status = json!({
        "state": "waiting_for_human_input",
        "pending_requests": [question(1, &json!("small")), question(2, &large), question(3, &json!(["a"]))],
    });
    let found = fitted(&status);
    assert_eq!(found["state"], status["state"]);
    let questions = &found["pending_requests"];
    assert_eq!(questions[0], status["pending_requests"][0]);
    assert_eq!(questions[2], status["pending_requests"][2]);
    assert_eq!(questions[1]["request_id"], "2");
    assert_eq!(questions[1]["data"]["type"], "json");
    assert!(questions[1]["data"]["value"]["note"].is_string());
}

#[test]
fn too_many_questions_and_inner_runs_wait_for_their_turn() {
    let questions: Vec<Value> = (0..1_100).map(|id| question(id, &json!("?"))).collect();
    let found = fitted(&json!({"state": "running", "pending_requests": questions}));
    let shown = found["pending_requests"].as_array().unwrap();
    assert!(shown.len() > 40, "{}", shown.len());
    assert_eq!(shown, &questions[..shown.len()]);

    let runs: JsonMap = (0..500)
        .map(|id| (id.to_string(), json!("r".repeat(71))))
        .collect();
    let found = fitted(&json!({"state": "running", "subworkflows": {"sub": runs}}));
    assert!(found["subworkflows"]["sub"].as_object().unwrap().len() > 80);
}

/// The status of another orchestration belongs to its code.
#[test]
fn a_status_of_another_form_stays_as_it_is() {
    let text = json!("x".repeat(9_000)).to_string();
    let mut answer = OrchestratorResponse {
        custom_status: Some(text.clone()),
        ..OrchestratorResponse::default()
    };
    fit(&mut answer);
    assert_eq!(answer.custom_status, Some(text));
}
