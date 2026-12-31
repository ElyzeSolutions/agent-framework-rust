//! A call of a function runs only after the service confirmed the normal end of the answer.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, Result};
use agent_framework_core::{Agent, AgentExt as _, Tool};
use agent_framework_testkit::{in_time, tool};
use http::StatusCode;
use serde_json::{Value, json};

use crate::agents::{agent_client, calls_function};
use crate::answers::{body, run};
use crate::foundry::client_of;
use crate::requests::Service;

/// How an answer with a call ends.
enum End {
    /// The last event of the service, or none.
    Event(Option<Value>),
    /// The state of an answer in one body.
    Whole(Value),
}

/// The service that sends a call and then this end.
fn service(end: &End) -> Service {
    let answer = calls_function(json!({}));
    match end {
        End::Whole(fields) => Service::with(StatusCode::OK, &calls_function(fields.clone())),
        End::Event(last) => {
            let mut start = answer.clone();
            start["status"] = "in_progress".into();
            start["output"] = json!([]);
            let item = &answer["output"][0];
            let mut events = vec![
                json!({"type": "response.created", "response": start}),
                json!({"type": "response.output_item.added", "output_index": 0, "item": item}),
                json!({"type": "response.output_item.done", "output_index": 0, "item": item}),
            ];
            events.extend(last.clone());
            Service::with_text(StatusCode::OK, body(&events))
        }
    }
}

/// Runs an agent at this service. The answer calls the function `my_func`.
async fn ask(agent: &impl Agent, end: &End) -> Result<AgentResponse> {
    let run = agent.run("Send it");
    match end {
        End::Whole(_) => in_time(run).await,
        End::Event(_) => in_time(run.stream().finish()).await,
    }
}

/// How often the function ran, for a model of a project and for an agent of a project.
fn calls(end: &End) -> [(u32, bool); 2] {
    let function = || -> Tool { tool("my_func", &[], |_| "ok".to_owned()) };
    run(async {
        let (first, second) = (function(), function());
        let model = ChatAgent::builder(client_of(&service(end))).tools(first.clone());
        // One request is enough. The service calls the function in each answer.
        let model = model.tool_loop(|config| config.limits.model_calls = 1);
        let of_model = ask(&model.build().unwrap(), end).await;
        let agent = agent_client(&service(end)).as_agent(|agent| {
            let agent = agent.tools(second.clone());
            agent.tool_loop(|config| config.limits.model_calls = 1)
        });
        let of_agent = ask(&agent.unwrap(), end).await;
        [
            (first.call_count(), of_model.is_ok()),
            (second.call_count(), of_agent.is_ok()),
        ]
    })
}

fn state(status: &str, fields: Value) -> Value {
    let mut state = calls_function(fields);
    state["status"] = status.into();
    state
}

#[test]
fn a_call_before_a_filter_a_guardrail_or_a_failure_does_not_run() {
    let reason = |reason: &str| json!({"incomplete_details": {"reason": reason}});
    let failure = json!({"error": {"code": "content_filter", "message": "Blocked by a guardrail"}});
    for (status, fields) in [
        ("incomplete", reason("content_filter")),
        ("incomplete", reason("max_output_tokens")),
        ("incomplete", reason("something_new")),
        ("failed", failure),
        ("cancelled", json!({})),
    ] {
        let state = state(status, fields);
        let event = json!({"type": format!("response.{status}"), "response": state});
        for end in [End::Whole(state.clone()), End::Event(Some(event.clone()))] {
            assert_eq!(calls(&end), [(0, false); 2], "{status}");
        }
    }
}

#[test]
fn a_call_before_an_error_or_an_early_end_of_the_stream_does_not_run() {
    let error = json!({"type": "error", "code": "content_filter", "message": "Blocked"});
    for last in [None, Some(error)] {
        assert_eq!(calls(&End::Event(last)), [(0, false); 2]);
    }
}

#[test]
fn a_call_in_a_completed_answer_runs() {
    let state = state("completed", json!({}));
    let event = json!({"type": "response.completed", "response": state});
    for end in [End::Whole(state.clone()), End::Event(Some(event.clone()))] {
        assert_eq!(calls(&end).map(|(count, _)| count), [1; 2]);
    }
}
