//! The turns of the participants.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponseUpdate, ErrorKind};
use agent_framework_orchestrations::MagenticBuilder;
use agent_framework_testkit::{ScriptedAgent, in_time};
use agent_framework_workflows::WorkflowEvent;

use crate::common::{echo, outputs, pairs, streamed};
use crate::magentic::{has, ledger, replay, satisfied, shown, team, warnings, work};

#[tokio::test]
async fn task_completes_after_multiple_rounds_async() {
    let go = work("Please work on the task");
    let manager = replay([
        "facts",
        "plan",
        &go,
        &satisfied(),
        "Multi-round task completed!",
    ]);
    let workflow = team(&manager).build().unwrap();
    let events = streamed(workflow.run("Complex multi-round task".to_owned())).await;
    assert_eq!(shown(&events), ["plan", "progress", "progress"]);
    let expected = pairs(&[("magentic_orchestrator", "Multi-round task completed!")]);
    assert_eq!(outputs(&events), expected);
}

#[tokio::test]
async fn next_speaker_invalid_triggers_final_answer_async() {
    let nobody = ledger(false, false, true, "NonExistentAgent", "Continue");
    let manager = replay([
        "facts",
        "plan",
        &nobody,
        &nobody,
        &nobody,
        "Forced to conclude",
    ]);
    let workflow = team(&manager).build().unwrap();
    let events = streamed(workflow.run("Do task".to_owned())).await;
    let last = warnings(&events).pop().unwrap();
    assert_eq!(last, "Invalid next speaker: NonExistentAgent");
    let expected = pairs(&[("magentic_orchestrator", "Forced to conclude")]);
    assert_eq!(outputs(&events), expected);
}

/// As in Python, the manager can correct an unknown name first. After that, the first participant speaks.
#[tokio::test]
async fn next_speaker_empty_falls_back_to_first_async() {
    let empty = ledger(false, false, true, "", "Please help with this task");
    let answers = [
        "facts",
        "plan",
        &empty,
        &empty,
        &empty,
        &satisfied(),
        "Done",
    ];
    let manager = replay(answers);
    let builder = team(&manager).intermediate_from_all();
    let events = streamed(builder.build().unwrap().run("Do the task".to_owned())).await;
    assert!(warnings(&events).pop().unwrap().contains("empty"));
    let spoke = |event: &WorkflowEvent| matches!(event, WorkflowEvent::Intermediate { executor_id, .. } if &**executor_id == "Worker");
    assert!(events.iter().any(spoke));
    assert_eq!(
        outputs(&events),
        pairs(&[("magentic_orchestrator", "Done")])
    );
}

#[tokio::test]
async fn run_coordination_round_forwards_participant_reply_to_manager_async() {
    let manager = replay(["Facts", "Plan", &work("Echo"), &satisfied(), "All good"]);
    let workflow = team(&manager).build().unwrap();
    streamed(workflow.run("Echo".to_owned())).await;
    let requests = manager.requests();
    assert_eq!(requests.len(), 5);
    assert!(!has(&requests[2].input, "Worker", "Worker reply"));
    assert!(has(&requests[3].input, "Worker", "Worker reply"));
    assert!(has(&requests[4].input, "Worker", "Worker reply"));
}

#[tokio::test]
async fn participant_receives_prior_participant_response_not_instruction_async() {
    let ask = |name: &str, say: &str| ledger(false, false, true, name, say);
    let manager = replay([
        "Facts",
        "Plan",
        &ask("HealthChecker", "check the framework"),
        &ask("DatabaseChecker", "check the database"),
        &satisfied(),
        "All systems checked",
    ]);
    let team = [echo("HealthChecker"), echo("DatabaseChecker")];
    let builder = MagenticBuilder::new(&team).manager_agent(manager);
    streamed(
        builder
            .build()
            .unwrap()
            .run("Check system health".to_owned()),
    )
    .await;
    assert_eq!(team[0].inputs(), [["check the framework"]]);
    let expected = [["HealthChecker reply", "check the database"]];
    assert_eq!(team[1].inputs(), expected);
    let heard = team[1].last_input();
    assert_eq!(heard[0].author_name.as_deref(), Some("HealthChecker"));
}

#[tokio::test]
async fn task_delegates_to_correct_agent_async() {
    let go = ledger(false, false, true, "WorkerA", "WorkerA please handle this");
    let manager = replay(["Facts", "Plan", &go, &satisfied(), "Delegated correctly!"]);
    let team = [echo("WorkerA"), echo("WorkerB")];
    let builder = MagenticBuilder::new(&team).manager_agent(manager);
    let workflow = builder.intermediate_from_all().build().unwrap();
    let events = streamed(workflow.run("Test delegation routing".to_owned())).await;
    let speakers = events.iter().filter_map(|event| match event {
        WorkflowEvent::Intermediate { executor_id, data } => {
            data.get::<AgentResponseUpdate>().map(|_| &**executor_id)
        }
        _ => None,
    });
    assert_eq!(speakers.collect::<Vec<_>>(), ["WorkerA"]);
    assert_eq!((team[0].runs(), team[1].runs()), (1, 0));
}

#[tokio::test]
async fn terminated_context_rejects_new_messages_async() {
    let manager: Arc<ScriptedAgent> = replay(["Facts", "Plan", &satisfied(), "Task done"]);
    let workflow = team(&manager).build().unwrap();
    streamed(workflow.run("Do the task".to_owned())).await;
    let error = in_time(workflow.run("Another message".to_owned())).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Workflow);
    assert!(error.to_string().contains("already been completed"));
    assert_eq!(manager.runs(), 4);
}
