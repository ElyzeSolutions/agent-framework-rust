//! From one event of a workflow to those of the protocol.

use agent_framework_ag_ui::{AgUiWorkflow, Event, WorkflowWriter};
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::Logs;
use agent_framework_workflows::{
    DataValue, ErrorDetails, RunState, WorkflowBuilder, WorkflowEvent,
};

use crate::support::workflow::{deltas, go, place_of, say, starts, written, written_in, yields};
use crate::support::*;

const PUBLIC: &str = "Workflow execution failed.";

fn invoked(executor_id: &str) -> WorkflowEvent {
    WorkflowEvent::ExecutorInvoked {
        executor_id: executor_id.into(),
        data: say("message for second"),
    }
}

fn completed(executor_id: &str) -> WorkflowEvent {
    WorkflowEvent::ExecutorCompleted {
        executor_id: executor_id.into(),
        data: vec![say("first result")],
    }
}

fn output(data: DataValue) -> WorkflowEvent {
    WorkflowEvent::Output {
        executor_id: "start".into(),
        data,
    }
}

/// Details that nobody outside of the server may see.
fn details(executor_id: Option<&str>) -> ErrorDetails {
    ErrorDetails {
        error_type: "TestError".to_owned(),
        message: "SYNTHETIC_MESSAGE".to_owned(),
        traceback: Some("SYNTHETIC_TRACEBACK".to_owned()),
        executor_id: executor_id.map(str::to_owned),
        extra: Some(object(&json!({"response": "SYNTHETIC_EXTRA"}))),
    }
}

fn failed_executor() -> WorkflowEvent {
    WorkflowEvent::ExecutorFailed {
        executor_id: "agent_1".into(),
        details: details(Some("agent_1")),
    }
}

/// The log has the reason one time, and the client gets nothing of it.
fn is_only_in_log(logs: &Logs, events: &Value) {
    assert!(!events.to_string().contains("SYNTHETIC"));
    let lines = logs.lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let line = &lines[0].1;
    assert!(line.contains("SYNTHETIC_MESSAGE") && line.contains("SYNTHETIC_TRACEBACK"));
    assert!(!line.contains("SYNTHETIC_EXTRA"));
}

fn activities(events: &Value) -> Value {
    of_type(events, "ACTIVITY_SNAPSHOT")
}

#[tokio::test]
async fn test_workflow_run_passthroughs_ag_ui_base_events() {
    let snapshot = json!({"type": "STATE_SNAPSHOT", "snapshot": {"active_agent": "flights"}});
    let event = Event::from_json(object(&snapshot)).unwrap();
    let events = go(&yields(vec![DataValue::new(event)])).await;
    assert_eq!(of_type(&events, "STATE_SNAPSHOT"), json!([snapshot]));
}

#[tokio::test]
async fn test_workflow_run_emits_run_error_when_stream_raises() {
    for emit_started in [false, true] {
        let logs = Logs::start();
        let start = starts("start", move |ctx| async move {
            if emit_started {
                ctx.output("Public progress".to_owned());
            }
            let text = "workflow stream exploded: SYNTHETIC_BACKEND_RESPONSE";
            Err(Error::new(ErrorKind::Other, text).into())
        });
        let start = start.build().unwrap();
        let workflow = WorkflowBuilder::new(&start).sensitive_data(true).build();
        let events = go(&AgUiWorkflow::new(workflow.unwrap())).await;
        let kinds = types(&events);
        assert_eq!(kinds.first().unwrap(), "RUN_STARTED");
        assert_eq!(kinds.last().unwrap(), "RUN_ERROR");
        assert_eq!(len(&of_type(&events, "RUN_ERROR")), 1);
        assert_eq!(of_type(&events, "RUN_FINISHED"), json!([]));
        if emit_started {
            assert!(place_of(&events, "TEXT_MESSAGE_END") < place_of(&events, "RUN_ERROR"));
        }
        let error = last(&events);
        assert!(is_filled(&error["code"]));
        assert_eq!(error["message"], PUBLIC);
        let lines = logs.lines();
        let reasons = lines
            .iter()
            .filter(|(_, line)| line.contains("SYNTHETIC_BACKEND_RESPONSE"));
        assert_eq!(reasons.count(), 1, "{lines:?}");
        let wire = events.to_string();
        assert!(!wire.contains("SYNTHETIC_BACKEND_RESPONSE") && !wire.contains("exploded"));
    }
}

#[test]
fn test_workflow_run_failed_event() {
    // The reader can stop at the error, or read to the end.
    for close_on_error in [false, true] {
        let logs = Logs::start();
        let mut writer = WorkflowWriter::new("run", "thread");
        let mut events = writer.write(&WorkflowEvent::Started);
        let details = details(None);
        events.extend(writer.write(&WorkflowEvent::Failed { details }));
        if !close_on_error {
            events.extend(writer.finish(&[], None));
        }
        let events = as_json(events);
        exactly(&events, &["RUN_STARTED", "RUN_ERROR"]);
        assert_eq!(events[1]["message"], PUBLIC);
        assert_eq!(events[1]["code"], "TestError");
        is_only_in_log(&logs, &events);
    }
}

#[test]
fn test_workflow_run_status_enum_state() {
    let state = RunState::Idle;
    let events = written(&[WorkflowEvent::Started, WorkflowEvent::Status { state }]);
    exactly(&events, &["RUN_STARTED", "RUN_FINISHED"]);
}

#[test]
fn test_executor_activity_ids_are_scoped_to_run() {
    let failed = |executor_id: &str| WorkflowEvent::ExecutorFailed {
        executor_id: executor_id.into(),
        details: details(None),
    };
    let ends: [&dyn Fn(&str) -> WorkflowEvent; 2] = [&completed, &failed];
    for end in ends {
        let ids_in = |run_id: &str| {
            let names = ["researcher", "writer"];
            let events = names.map(|name| [invoked(name), end(name)]).concat();
            let found = activities(&written_in(run_id, &events));
            let executors: Value = items(&found)
                .map(|it| it["content"]["executor_id"].clone())
                .collect();
            assert_eq!(
                executors,
                json!(["researcher", "researcher", "writer", "writer"])
            );
            each(&found, "messageId")
        };
        let (one, two) = (ids_in("first-run"), ids_in("second-run"));
        assert_eq!(one[0], one[1]);
        assert_eq!(one[2], one[3]);
        assert_ne!(one[0], one[2]);
        assert!(set(&one).is_disjoint(&set(&two)));
    }
}

#[test]
fn test_executor_activity_content_is_id_and_status() {
    let events = ["first", "second"].map(|name| [invoked(name), completed(name)]);
    let found = activities(&written(&events.concat()));
    assert_eq!(
        each(&found, "content"),
        json!([
            {"executor_id": "first", "status": "in_progress"},
            {"executor_id": "first", "status": "completed"},
            {"executor_id": "second", "status": "in_progress"},
            {"executor_id": "second", "status": "completed"},
        ])
    );
}

#[test]
fn test_executor_activity_ids_do_not_collide_with_delimiters() {
    let id_of = |(run_id, executor_id): (&str, &str)| {
        let found = activities(&written_in(run_id, &[invoked(executor_id)]));
        assert_eq!(len(&found), 1);
        found[0]["messageId"].clone()
    };
    assert_ne!(id_of(("a", "b:executor:c")), id_of(("a:executor:b", "c")));
}

#[test]
fn test_workflow_run_executor_invoked_drains_text() {
    let events = written(&[
        WorkflowEvent::Started,
        output(say("Hello world")),
        invoked("agent_1"),
        completed("agent_1"),
    ]);
    assert!(place_of(&events, "TEXT_MESSAGE_END") < place_of(&events, "STEP_STARTED"));
}

#[test]
fn test_workflow_run_executor_failed_event() {
    for emit_failed in [false, true] {
        let logs = Logs::start();
        let mut run = vec![WorkflowEvent::Started, failed_executor()];
        if emit_failed {
            let details = details(Some("agent_1"));
            run.push(WorkflowEvent::Failed { details });
        }
        let events = written(&run);
        let activity = activities(&events);
        assert_eq!(len(&activity), 1);
        let content = &activity[0]["content"];
        assert_eq!(content["status"], "failed");
        assert_eq!(content["executor_id"], "agent_1");
        let public = json!({"message": PUBLIC, "error_type": "TestError"});
        assert_eq!(content["details"], public);
        let (end, other) = if emit_failed {
            ("RUN_ERROR", "RUN_FINISHED")
        } else {
            ("RUN_FINISHED", "RUN_ERROR")
        };
        assert_eq!(last(&events)["type"], end);
        assert_eq!(len(&of_type(&events, end)), 1);
        assert_eq!(of_type(&events, other), json!([]));
        is_only_in_log(&logs, &events);
    }
}

#[test]
fn test_workflow_run_list_base_event_output() {
    let snapshot = |state: Value| {
        let event = json!({"type": "STATE_SNAPSHOT", "snapshot": state});
        DataValue::new(Event::from_json(object(&event)).unwrap())
    };
    let list = [snapshot(json!({"a": 1})), snapshot(json!({"b": 2}))];
    let events = written(&[WorkflowEvent::Started, output(DataValue::list(list.into()))]);
    let found = each(&of_type(&events, "STATE_SNAPSHOT"), "snapshot");
    assert_eq!(found, json!([{"a": 1}, {"b": 2}]));
}

#[test]
fn test_workflow_run_late_run_started() {
    exactly(&written(&[]), &["RUN_STARTED", "RUN_FINISHED"]);
}

#[test]
fn test_workflow_run_last_assistant_text_update() {
    let events = [
        WorkflowEvent::Started,
        output(say("First text")),
        output(say("Second text")),
    ];
    assert_eq!(
        deltas(&written(&events)),
        json!(["First text", "Second text"])
    );
}

#[test]
fn test_workflow_run_superstep_events() {
    let events = written(&[
        WorkflowEvent::Started,
        WorkflowEvent::SuperstepStarted { iteration: 1 },
        WorkflowEvent::SuperstepCompleted { iteration: 1 },
    ]);
    for kind in ["STEP_STARTED", "STEP_FINISHED"] {
        let names = each(&of_type(&events, kind), "stepName");
        assert_eq!(names, json!(["superstep:1"]));
    }
}

#[test]
fn test_workflow_run_non_terminal_status_emits_custom() {
    let state = RunState::InProgress;
    let events = written(&[WorkflowEvent::Started, WorkflowEvent::Status { state }]);
    let states = each(&custom(&events, "status"), "value");
    assert_eq!(states, json!([{"state": "IN_PROGRESS"}]));
}
