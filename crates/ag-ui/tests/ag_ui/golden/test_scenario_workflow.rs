//! The whole streams of a workflow: its text, its steps, its questions and its errors.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::AgUiWorkflow;
use agent_framework_core::types::{Content, Error, ErrorKind, Message};
use agent_framework_testkit::Logs;
use agent_framework_workflows::{
    DataValue, Executor, ExecutorBuilder, WorkflowBuilder, WorkflowData,
};

use crate::support::workflow::{
    Dict, Open, alone, answers, decision, deltas, dict, go, place_of, refund, response, resumes,
    run, say, show, starts, texts, yields,
};
use crate::support::*;

/// One executor that asks this, and takes an answer of the type `A`.
fn asks_for<A: WorkflowData>(id: &'static str, question: Value) -> AgUiWorkflow {
    show(starts("requester", move |ctx| {
        ctx.ask_with_id::<_, A>(id, dict(&question));
        async { Ok(()) }
    }))
}

fn asks_flight() -> AgUiWorkflow {
    let options = json!([{"airline": "KLM"}]);
    let question = json!({"message": "Choose a flight", "options": options, "agent": "flights"});
    asks_for::<Dict>("flights-choice", question)
}

fn asks_words(id: &'static str, question: &'static str) -> ExecutorBuilder {
    starts("requester", move |ctx| async move {
        ctx.ask_with_id::<_, String>(id, question.to_owned());
        Ok(())
    })
}

/// The steps with this name have a begin and an end.
fn has_step(events: &Value, name: &str) {
    for kind in ["STEP_STARTED", "STEP_FINISHED"] {
        let names = each(&of_type(events, kind), "stepName");
        assert!(has(names, name), "{kind} of {name}");
    }
}

fn executor_activities(events: &Value) -> Value {
    let all = of_type(events, "ACTIVITY_SNAPSHOT");
    let own = items(&all).filter(|event| event["activityType"] == "executor");
    own.cloned().collect()
}

fn needs_resume(events: &Value) {
    has_type(events, "RUN_STARTED");
    assert_eq!(codes(events), json!(["WORKFLOW_RESUME_REQUIRED"]));
}

#[tokio::test]
async fn test_workflow_text_output_golden_sequence() {
    let events = go(&yields(vec![say("Hello from workflow!")])).await;
    sound(&events);
    has_type(&events, "TEXT_MESSAGE_START");
    has_type(&events, "TEXT_MESSAGE_END");
    assert!(has(deltas(&events), "Hello from workflow!"));
}

#[tokio::test]
async fn test_workflow_text_output_message_id_consistency() {
    let events = go(&yields(vec![say("echo reply")])).await;
    has_type(&events, "TEXT_MESSAGE_CONTENT");
    texts_balanced(&events);
}

#[tokio::test]
async fn test_workflow_executor_lifecycle_events() {
    let events = go(&yields(vec![say("done")])).await;
    has_step(&events, "responder");
    assert!(is_filled(&executor_activities(&events)));
}

#[tokio::test]
async fn test_workflow_activity_events_do_not_repeat_executor_payloads() {
    let first = starts("first", |ctx| async move {
        ctx.send("message for second".to_owned());
        ctx.output("first result".to_owned());
        Ok(())
    });
    let first = first.build().unwrap();
    let second = Executor::builder("second").on(|_: String, ctx: Open| async move {
        ctx.output("final text".to_owned());
        Ok(())
    });
    let second = second.build().unwrap();
    let workflow = WorkflowBuilder::new(&first).output_from([&second]);
    let workflow = workflow.edge(&first, &second).build().unwrap();
    let events = go(&AgUiWorkflow::new(workflow)).await;
    no_error(&events);
    let activities = executor_activities(&events);
    assert!(is_filled(&activities));
    for activity in items(&activities) {
        let content = activity["content"].as_object().unwrap();
        assert_eq!(content.len(), 2);
        assert!(content.contains_key("executor_id") && content.contains_key("status"));
    }
    assert_eq!(deltas(&events), json!(["final text"]));
    has_step(&events, "first");
    has_step(&events, "second");
    let wire = events.to_string();
    assert!(!wire.contains("message for second") && !wire.contains("first result"));
}

#[tokio::test]
async fn test_workflow_executor_step_ordering() {
    in_order(
        &go(&yields(vec![say("ordered output")])).await,
        &[
            "RUN_STARTED",
            "STEP_STARTED",
            "TEXT_MESSAGE_START",
            "TEXT_MESSAGE_CONTENT",
            "STEP_FINISHED",
            "RUN_FINISHED",
        ],
    );
}

#[tokio::test]
async fn test_workflow_dict_output_maps_to_custom_event() {
    let value = json!({"count": 42, "status": 1});
    let events = go(&yields(vec![DataValue::json(value.clone())])).await;
    sound(&events);
    let outputs = custom(&events, "workflow_output");
    assert_eq!(each(&outputs, "value"), json!([value]));
    assert_eq!(deltas(&events), json!([]));
}

#[tokio::test]
async fn test_workflow_base_event_passthrough() {
    let state = json!({"type": "STATE_SNAPSHOT", "snapshot": {"active_agent": "flights"}});
    let events = go(&yields(vec![DataValue::new(event(&state))])).await;
    bookends(&events);
    assert_eq!(of_type(&events, "STATE_SNAPSHOT"), json!([state]));
}

#[tokio::test]
async fn test_workflow_agent_response_output_extracts_latest_assistant() {
    let answer = response(&json!([
        {"role": "user", "contents": said("My order is damaged")},
        {"role": "assistant", "contents": said("I'll process your replacement.")},
    ]));
    let events = go(&yields(vec![answer])).await;
    sound(&events);
    let expected = json!(["I'll process your replacement."]);
    assert_eq!(deltas(&events), expected);
}

#[tokio::test]
async fn test_workflow_custom_events() {
    let workflow = show(starts("progress_tracker", |ctx| async move {
        ctx.emit("custom_progress", json!({"progress": 25}));
        ctx.output("In progress...".to_owned());
        ctx.emit("custom_progress", json!({"progress": 100}));
        Ok(())
    }));
    let events = go(&workflow).await;
    sound(&events);
    let values = each(&custom(&events, "custom_progress"), "value");
    assert_eq!(values, json!([{"progress": 25}, {"progress": 100}]));
}

#[tokio::test]
async fn test_workflow_request_info_tool_call_lifecycle() {
    let events = go(&show(asks_words("req-1", "Need approval"))).await;
    sound(&events);
    in_order(
        &events,
        &[
            "RUN_STARTED",
            "TOOL_CALL_START",
            "TOOL_CALL_ARGS",
            "TOOL_CALL_END",
            "CUSTOM",
            "RUN_FINISHED",
        ],
    );
    let start = first(&events, "TOOL_CALL_START");
    assert_eq!(start["toolCallId"], "req-1");
    assert_eq!(start["toolCallName"], "request_info");
    let arguments = first(&events, "TOOL_CALL_ARGS");
    assert_eq!(arguments["toolCallId"], "req-1");
    assert_eq!(loads(&arguments["delta"])["request_id"], "req-1");
}

#[tokio::test]
async fn test_workflow_request_info_interrupt_in_run_finished() {
    let interrupts = interrupts_in(&go(&asks_flight()).await);
    assert_eq!(len(&interrupts), 1);
    assert_eq!(interrupts[0]["id"], "flights-choice");
    let value = &interrupts[0]["metadata"]["agent_framework"]["value"];
    assert_eq!(value["agent"], "flights");
}

#[tokio::test]
async fn test_workflow_request_info_emits_interrupt_card_event() {
    let question = json!({"message": "Pick one", "options": ["A", "B"]});
    let events = go(&asks_for::<Dict>("pick-1", question)).await;
    assert!(is_filled(&custom(&events, "WorkflowInterruptEvent")));
}

#[tokio::test]
async fn test_workflow_text_drained_before_request_info() {
    let workflow = show(starts("text_then_request", |ctx| async move {
        ctx.output("Please confirm this action.".to_owned());
        ctx.ask_with_id::<_, String>("approval-1", "Need approval".to_owned());
        Ok(())
    }));
    let events = go(&workflow).await;
    sound(&events);
    assert!(place_of(&events, "TEXT_MESSAGE_END") < place_of(&events, "TOOL_CALL_START"));
}

#[tokio::test]
async fn test_workflow_skips_duplicate_text_from_snapshot() {
    let words = "Order processed successfully.";
    let answer = response(&json!([
        {"role": "user", "contents": said("process order")},
        {"role": "assistant", "contents": said(words)},
    ]));
    let events = go(&yields(vec![say(words), answer])).await;
    texts_balanced(&events);
    assert_eq!(deltas(&events), json!([words]));
}

#[tokio::test]
async fn test_workflow_skips_consecutive_duplicate_outputs() {
    let events = go(&yields(vec![say("Done!"), say("Done!")])).await;
    texts_balanced(&events);
    assert_eq!(deltas(&events), json!(["Done!"]));
}

#[tokio::test]
async fn test_workflow_emits_distinct_consecutive_outputs() {
    let events = go(&yields(vec![say("First part. "), say("Second part.")])).await;
    texts_balanced(&events);
    assert_eq!(deltas(&events), json!(["First part. ", "Second part."]));
}

#[tokio::test]
async fn test_workflow_error_emits_run_error_event() {
    let logs = Logs::start();
    let failing = starts("failing", |_| async {
        Err(Error::new(ErrorKind::Other, "workflow exploded").into())
    });
    let failing = failing.build().unwrap();
    // The text of an error can have private data, so the log has it only with this switch.
    let workflow = WorkflowBuilder::new(&failing).sensitive_data(true).build();
    let events = go(&AgUiWorkflow::new(workflow.unwrap())).await;
    assert_eq!(types(&events)[0], "RUN_STARTED");
    assert_eq!(len(&codes(&events)), 1);
    assert_eq!(of_type(&events, "RUN_FINISHED"), json!([]));
    let error = first(&events, "RUN_ERROR");
    assert!(is_filled(&error["code"]) && is_filled(&error["message"]));
    assert!(!events.to_string().contains("workflow exploded"));
    let lines = logs.lines();
    let reasons = lines
        .iter()
        .filter(|(_, line)| line.contains("workflow exploded"));
    assert_eq!(reasons.count(), 1, "{lines:?}");
}

#[tokio::test]
async fn test_workflow_error_preserves_bookend_structure() {
    // The start executor cannot read messages, so the workflow fails before its first event.
    let start = Executor::builder("start").on(|_: bool, _: Open| async { Ok(()) });
    let events = go(&show(start)).await;
    assert_eq!(types(&events)[0], "RUN_STARTED");
    has_type(&events, "RUN_ERROR");
}

#[tokio::test]
async fn test_workflow_interrupt_resume_round_trip() {
    let executor = asks_words("choice-1", "Choose an option");
    let workflow = show(
        executor.on_answer(|_: String, answer: String, ctx: Open| async move {
            ctx.output(format!("You chose: {answer}"));
            Ok(())
        }),
    );
    let events = go(&workflow).await;
    sound(&events);
    assert_eq!(interrupts_in(&events)[0]["id"], "choice-1");
    let answer = answers(&json!("choice-1"), &json!("Option A"));
    let events = run(&workflow, &answer).await;
    sound(&events);
    assert!(texts(&events).contains("Option A"));
    is_over(&events);
}

#[tokio::test]
async fn test_workflow_forwarded_props_resume() {
    let workflow = asks_for::<Dict>("pick", json!({"options": [{"name": "A"}]}));
    go(&workflow).await;
    let resume = resumes("pick", &json!({"name": "A"}))["resume"].clone();
    let props = json!({"command": {"resume": resume}});
    let input = json!({"messages": [], "forwarded_props": props});
    let events = run(&workflow, &input).await;
    sound(&events);
    is_over(&events);
}

#[tokio::test]
async fn test_workflow_empty_turn_with_pending_request_emits_run_error() {
    let workflow = asks_for::<Dict>("pick-one", json!({"prompt": "choose"}));
    go(&workflow).await;
    needs_resume(&run(&workflow, &json!({"messages": []})).await);
}

#[tokio::test]
async fn test_workflow_empty_turn_no_pending_requests() {
    let workflow = yields(vec![say("done")]);
    go(&workflow).await;
    sound(&run(&workflow, &json!({"messages": []})).await);
}

#[tokio::test]
async fn test_workflow_usage_output_maps_to_custom_event() {
    let usage = json!({
        "input_token_count": 100,
        "output_token_count": 50,
        "total_token_count": 150,
    });
    let usage = content(&json!({"type": "usage", "usage_details": usage}));
    let events = go(&yields(vec![DataValue::new::<Content>(usage)])).await;
    sound(&events);
    let found = custom(&events, "usage");
    assert_eq!(len(&found), 1);
    assert_eq!(found[0]["value"]["input_token_count"], 100);
    assert_eq!(found[0]["value"]["total_token_count"], 150);
}

#[tokio::test]
async fn test_workflow_approval_flow_round_trip() {
    let workflow = show(refund());
    let first = go(&workflow).await;
    sound(&first);
    let answer = answers(&json!("approval-1"), &decision(&first, true));
    let events = run(&workflow, &answer).await;
    sound(&events);
    assert!(texts(&events).contains("approved"));
    is_over(&events);
}

#[tokio::test]
async fn test_workflow_message_list_resume() {
    let executor = starts("msg_request", |ctx| async move {
        let question = dict(&json!({"prompt": "Need follow-up"}));
        ctx.ask_with_id::<_, Vec<Message>>("handoff", question);
        Ok(())
    });
    let workflow = show(executor.on_answer(
        |_: Dict, answer: Vec<Message>, ctx: Open| async move {
            ctx.output(format!("Got: {}", answer[0].text()));
            Ok(())
        },
    ));
    go(&workflow).await;
    let words = json!([{"role": "user", "contents": said("Ship a replacement")}]);
    let events = run(&workflow, &answers(&json!("handoff"), &words)).await;
    sound(&events);
    assert!(texts(&events).contains("replacement"));
}

#[tokio::test]
async fn test_workflow_plain_text_does_not_resume_pending_dict_request() {
    let workflow = asks_flight();
    go(&workflow).await;
    let asked = json!({
        "id": "flights-choice",
        "type": "function",
        "function": {"name": "request_info", "arguments": "{}"},
    });
    let input = json!({"messages": [
        {"role": "assistant", "content": "", "tool_calls": [asked]},
        {"role": "user", "content": "I prefer KLM please"},
    ]});
    needs_resume(&run(&workflow, &input).await);
}

#[tokio::test]
async fn test_workflow_factory_thread_scoping() {
    let workflow = AgUiWorkflow::per_thread(|thread| {
        let words = format!("Thread: {thread}");
        Ok(alone(starts("echo", move |ctx| {
            ctx.output(words.clone());
            async { Ok(()) }
        })))
    });
    for thread in ["thread-a", "thread-b"] {
        let events = run(&workflow, &user_in(thread, "go")).await;
        bookends(&events);
        assert_eq!(texts(&events), format!("Thread: {thread}"));
    }
}

#[tokio::test]
async fn test_workflow_sequential_request_info_interrupts() {
    let name = Arc::new(Mutex::new(String::new()));
    let known = Arc::clone(&name);
    let first = starts("name_requester", |ctx| async move {
        ctx.ask_with_id::<_, String>("name-req", "What's your name?".to_owned());
        Ok(())
    });
    let first = first.on_answer(|_: String, answer: String, ctx: Open| async move {
        ctx.send(answer);
        Ok(())
    });
    let second = Executor::builder("dest_requester").on(move |message: String, ctx: Open| {
        *name.lock().unwrap() = message;
        ctx.ask_with_id::<_, String>("dest-req", "Where to?".to_owned());
        async { Ok(()) }
    });
    let second = second.on_answer(move |_: String, answer: String, ctx: Open| {
        let name = known.lock().unwrap().clone();
        ctx.output(format!("Booking for {name} to {answer}"));
        async { Ok(()) }
    });
    let (first, second) = (first.build().unwrap(), second.build().unwrap());
    let workflow = WorkflowBuilder::new(&first).edge(&first, &second);
    let workflow = AgUiWorkflow::new(workflow.build().unwrap());

    let events = go(&workflow).await;
    sound(&events);
    assert_eq!(interrupts_in(&events)[0]["id"], "name-req");
    let answer = answers(&json!("name-req"), &json!("Alice"));
    let events = run(&workflow, &answer).await;
    sound(&events);
    assert_eq!(interrupts_in(&events)[0]["id"], "dest-req");
    let answer = answers(&json!("dest-req"), &json!("Paris"));
    let events = run(&workflow, &answer).await;
    sound(&events);
    assert_eq!(texts(&events), "Booking for Alice to Paris");
    is_over(&events);
}
