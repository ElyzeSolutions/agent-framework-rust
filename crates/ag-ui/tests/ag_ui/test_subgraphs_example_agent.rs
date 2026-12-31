//! The travel planner of the examples.

use agent_framework_ag_ui::AgUiWorkflow;

use crate::support::travel::{klm, planner, ritz, united};
use crate::support::workflow::{answers, resumes, run};
use crate::support::*;

fn in_thread(input: Value) -> Value {
    joined(&[input, json!({"thread_id": "thread-subgraphs"})])
}

/// Says something, and returns the events of the pause for the flight.
async fn start(planner: &AgUiWorkflow) -> Value {
    let events = run(planner, &in_thread(user("Plan a trip for me"))).await;
    assert_eq!(agent_of(&events), "flights");
    events
}

/// The person chooses this, as text.
async fn choose(planner: &AgUiWorkflow, events: &Value, choice: &Value) -> Value {
    let id = &interrupts_in(events)[0]["id"];
    run(planner, &in_thread(answers(id, &json!(dumps(choice))))).await
}

/// The agent that asks at the end of the run.
fn agent_of(events: &Value) -> Value {
    let question = &interrupts_in(events)[0];
    question["metadata"]["agent_framework"]["value"]["agent"].clone()
}

#[tokio::test]
async fn test_subgraphs_example_initial_run_emits_flight_interrupt() {
    let events = start(&planner()).await;
    assert_eq!(types(&events)[0], "RUN_STARTED");
    has_type(&events, "STATE_SNAPSHOT");
    has_type(&events, "TEXT_MESSAGE_CONTENT");
    for kind in ["STEP_STARTED", "STEP_FINISHED"] {
        let names = each(&of_type(&events, kind), "stepName");
        assert!(has(&names, "supervisor_agent") && has(&names, "flights_agent"));
    }
    let question = &interrupts_in(&events)[0]["metadata"]["agent_framework"]["value"];
    assert_eq!(len(&question["options"]), 2);
    assert_eq!(question["options"][0]["airline"], "KLM");
    let names = each(&of_type(&events, "CUSTOM"), "name");
    assert!(has(names, "WorkflowInterruptEvent"));
}

#[tokio::test]
async fn test_subgraphs_example_resume_flow_reaches_completion() {
    let planner = planner();
    let first = start(&planner).await;
    let second = choose(&planner, &first, &united()).await;
    assert_eq!(agent_of(&second), "hotels");
    let third = choose(&planner, &second, &ritz()).await;
    is_over(&third);
    let state = state_in(&third);
    assert_eq!(state["planning_step"], "complete");
    assert_eq!(state["active_agent"], "supervisor");
    assert_eq!(state["itinerary"]["flight"]["airline"], "United");
    assert_eq!(state["itinerary"]["hotel"]["name"], "The Ritz-Carlton");
    assert_eq!(len(&state["experiences"]), 4);
}

#[tokio::test]
async fn test_subgraphs_example_requires_structured_resume_for_selection() {
    let planner = planner();
    let first = start(&planner).await;
    let words = in_thread(user("Let's do the United flight"));
    let second = run(&planner, &words).await;
    assert_eq!(codes(&second), json!(["WORKFLOW_RESUME_REQUIRED"]));
    assert_eq!(of_type(&second, "TEXT_MESSAGE_CONTENT"), json!([]));
    let third = choose(&planner, &first, &united()).await;
    assert_eq!(agent_of(&third), "hotels");
    let flight = &state_in(&third)["itinerary"]["flight"];
    assert_eq!(flight["airline"], "United");
}

#[tokio::test]
async fn test_subgraphs_example_forwarded_command_resume_reaches_hotels_interrupt() {
    let planner = planner();
    let first = start(&planner).await;
    let id = text(&interrupts_in(&first)[0]["id"]);
    let resume = resumes(&id, &klm())["resume"].clone();
    let props = json!({"command": {"resume": resume}});
    let input = in_thread(json!({"messages": [], "forwarded_props": props}));
    let second = run(&planner, &input).await;
    assert_eq!(agent_of(&second), "hotels");
    assert_ne!(interrupts_in(&second)[0]["id"], json!(id));
}
