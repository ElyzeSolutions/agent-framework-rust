//! What the manager thinks about the progress.

use agent_framework_orchestrations::MagenticOrchestratorEvent;
use agent_framework_workflows::WorkflowEvent;

use crate::common::{outputs, pairs, streamed};
use crate::magentic::{ledger, replay, satisfied, shown, team, warnings, work};

fn is_final(events: &[WorkflowEvent], text: &str) {
    assert_eq!(outputs(events), pairs(&[("magentic_orchestrator", text)]));
}

#[tokio::test]
async fn initial_plan_emits_plan_created_event_async() {
    let manager = replay(["The facts", "Step 1", &satisfied(), "Done"]);
    let workflow = team(&manager).build().unwrap();
    let events = streamed(workflow.run("Do task".to_owned())).await;
    assert_eq!(shown(&events), ["plan", "progress"]);
    let plan = events.iter().find_map(|event| match event {
        WorkflowEvent::Custom { data, .. } => match data.get()? {
            MagenticOrchestratorEvent::PlanCreated(plan) => Some(plan.text()),
            _ => None,
        },
        _ => None,
    });
    let plan = plan.unwrap();
    for part in ["Do task", "- Worker: ", "The facts", "Step 1"] {
        assert!(plan.contains(part), "{plan}");
    }
}

#[tokio::test]
async fn progress_ledger_updated_event_emitted_async() {
    let manager = replay(["Facts", "Plan", &satisfied(), "Done"]);
    let workflow = team(&manager).build().unwrap();
    let events = streamed(workflow.run("Do task".to_owned())).await;
    let ledger = events.iter().find_map(|event| match event {
        WorkflowEvent::Custom { data, .. } => match data.get()? {
            MagenticOrchestratorEvent::ProgressLedgerUpdated(ledger) => Some(ledger),
            _ => None,
        },
        _ => None,
    });
    let ledger = ledger.unwrap();
    assert!(ledger.is_request_satisfied.answer);
    assert_eq!(ledger.is_request_satisfied.reason, "test reason");
}

#[tokio::test]
async fn progress_ledger_retry_on_parse_failure_async() {
    let say = "Done after retry, even with quoted braces \"}\" and a backslash \\";
    let good = ledger(true, false, true, "Worker", say);
    let cases = [
        (
            "This has no JSON object",
            "No JSON object found.",
            format!("The ledger follows:\n```JSON\n{good}\n```\n"),
        ),
        (
            "The ledger is {\"answer\": true",
            "Unbalanced JSON braces.",
            format!("The ledger follows: {good}\nTrailing note: {{not part of the ledger}}"),
        ),
    ];
    for (bad, problem, good) in cases {
        let manager = replay(["Facts", "Plan", bad, &good, "Completed after ledger retry"]);
        let workflow = team(&manager).build().unwrap();
        let events = streamed(workflow.run("Do task".to_owned())).await;
        let warnings = warnings(&events);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(problem), "{warnings:?}");
        is_final(&events, "Completed after ledger retry");
    }
}

#[tokio::test]
async fn progress_ledger_max_retries_triggers_reset_async() {
    let manager = replay([
        "Initial facts",
        "Initial plan",
        "not json at all",
        "still not json",
        "definitely not json",
        "Fresh facts",
        "Fresh plan",
        &satisfied(),
        "Recovered",
    ]);
    let workflow = team(&manager).build().unwrap();
    let events = streamed(workflow.run("Do task".to_owned())).await;
    let warnings = warnings(&events);
    assert_eq!(warnings.len(), 3);
    assert!(warnings[2].contains("triggering reset"), "{warnings:?}");
    assert_eq!(shown(&events), ["plan", "replan", "progress"]);
    is_final(&events, "Recovered");
}

#[tokio::test]
async fn progress_made_decrements_stall_count_async() {
    let stalled = ledger(false, true, true, "Worker", "Keep trying");
    // With the limit of one, the third look counts one again and not two.
    let answers = [
        "Facts",
        "Plan",
        &stalled,
        &work("Good"),
        &stalled,
        &satisfied(),
    ];
    let answers = answers.iter().copied().chain(["Completed without reset!"]);
    let manager = replay(answers);
    let workflow = team(&manager).max_stalls(1).build().unwrap();
    let events = streamed(workflow.run("Test stall decrement".to_owned())).await;
    let progress = ["progress"; 4];
    assert_eq!(shown(&events)[..1], ["plan"]);
    assert_eq!(shown(&events)[1..], progress);
    is_final(&events, "Completed without reset!");
}

#[tokio::test]
async fn consecutive_stalls_trigger_reset_async() {
    let manager = replay([
        "Initial facts",
        "Initial plan",
        &ledger(false, true, true, "Worker", "Keep trying"),
        &ledger(false, false, false, "Worker", "No progress"),
        "Fresh facts",
        "Fresh plan",
        &satisfied(),
        "Recovered",
    ]);
    let workflow = team(&manager).max_stalls(1).build().unwrap();
    let events = streamed(workflow.run("Test consecutive stalls".to_owned())).await;
    let expected = ["plan", "progress", "progress", "replan", "progress"];
    assert_eq!(shown(&events), expected);
    is_final(&events, "Recovered");
}
