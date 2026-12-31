//! Calls and results in the outputs of a workflow.

use agent_framework_workflows::{DataValue, WorkflowBuilder};

use agent_framework_ag_ui::AgUiWorkflow;
use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, tool};
use agent_framework_workflows::AgentExecutor;

use crate::support::workflow::{
    Open, approval, decision, deltas, go, place, place_of, response, resumes, run, say, show,
    starts, update, yields,
};
use crate::support::*;

fn weather() -> Value {
    call("get_weather", "weather-call", json!({"city": "Seattle"}))
}

fn sunny() -> Value {
    function_result("weather-call", "Sunny in Seattle")
}

fn message(role: &str, contents: &[Value]) -> Value {
    json!({"role": role, "contents": contents})
}

fn ids(events: &Value, kind: &str) -> Value {
    each(&of_type(events, kind), "toolCallId")
}

#[tokio::test]
async fn test_workflow_participant_tool_call_emits_standard_tool_events() {
    let client = FakeClient::new([
        calls("get_weather", "weather-call", json!({"city": "Seattle"})),
        says("The weather is sunny."),
    ]);
    let agent = chat_agent(
        &client,
        tool("get_weather", &["city"], |_| "Sunny in Seattle".into()),
    );
    let agent = AgentExecutor::new(std::sync::Arc::new(agent))
        .build()
        .unwrap();
    let workflow = WorkflowBuilder::new(&agent).output_from_all().build();
    let workflow = AgUiWorkflow::new(workflow.unwrap());
    let events = run(&workflow, &user("What is the weather in Seattle?")).await;

    let of_tools = items(&events).filter(|event| text(&event["type"]).starts_with("TOOL_CALL_"));
    let of_tools: Value = of_tools.cloned().collect();
    exactly(
        &of_tools,
        &[
            "TOOL_CALL_START",
            "TOOL_CALL_ARGS",
            "TOOL_CALL_END",
            "TOOL_CALL_RESULT",
        ],
    );
    assert_eq!(of_tools[0]["toolCallName"], "get_weather");
    assert!(items(&of_tools).all(|event| event["toolCallId"] == "weather-call"));
    assert_eq!(custom(&events, "workflow_output"), json!([]));
}

#[tokio::test]
async fn test_workflow_metadata_only_updates_do_not_emit_custom_output() {
    for intermediate in [false, true] {
        let update =
            json!({"contents": [], "additional_properties": {"custom": {"metadata": "only"}}});
        let update = DataValue::new(agent_update(&update));
        let participant = starts("participant", move |ctx| {
            ctx.output(update.clone());
            async { Ok(()) }
        });
        let participant = participant.build().unwrap();
        let none: [&agent_framework_workflows::Executor; 0] = [];
        let builder = WorkflowBuilder::new(&participant);
        let builder = if intermediate {
            builder.output_from(none).intermediate_from([&participant])
        } else {
            builder.output_from([&participant]).intermediate_from(none)
        };
        let events = go(&AgUiWorkflow::new(builder.build().unwrap())).await;
        assert_eq!(custom(&events, "workflow_output"), json!([]));
        no_error(&events);
        bookends(&events);
    }
}

#[tokio::test]
async fn test_workflow_stream_reconciles_result_from_final_response() {
    let answer = response(&json!([
        message("assistant", &[weather()]),
        message("tool", &[sunny()]),
        message("assistant", &[said("The weather is sunny.")[0].clone()]),
    ]));
    let events = go(&yields(vec![update(&json!([weather()]), None), answer])).await;
    assert_eq!(ids(&events, "TOOL_CALL_START"), json!(["weather-call"]));
    assert_eq!(ids(&events, "TOOL_CALL_RESULT"), json!(["weather-call"]));
    let result = first(&events, "TOOL_CALL_RESULT");
    assert_eq!(result["content"], "Sunny in Seattle");
}

#[tokio::test]
async fn test_workflow_stream_does_not_repeat_finalized_result_from_latest_assistant_message() {
    let words = said("The weather is sunny.")[0].clone();
    let answer = response(&json!([
        message("assistant", &[weather()]),
        message("assistant", &[sunny(), words]),
    ]));
    let events = go(&yields(vec![update(&json!([weather()]), None), answer])).await;
    assert_eq!(ids(&events, "TOOL_CALL_END"), json!(["weather-call"]));
    assert_eq!(ids(&events, "TOOL_CALL_RESULT"), json!(["weather-call"]));
    let result = first(&events, "TOOL_CALL_RESULT");
    assert_eq!(result["content"], "Sunny in Seattle");
    assert_eq!(deltas(&events), json!(["The weather is sunny."]));
}

#[tokio::test]
async fn test_workflow_stream_preserves_finalized_result_when_text_was_already_streamed() {
    let words = said("The weather is sunny.");
    let answer = response(&json!([
        message("assistant", &[weather()]),
        message("assistant", &[sunny(), words[0].clone()]),
    ]));
    let outputs = vec![
        update(&json!([weather()]), None),
        update(&words, Some("assistant")),
        answer,
    ];
    let events = go(&yields(outputs)).await;
    assert_eq!(ids(&events, "TOOL_CALL_END"), json!(["weather-call"]));
    assert_eq!(ids(&events, "TOOL_CALL_RESULT"), json!(["weather-call"]));
    let result = first(&events, "TOOL_CALL_RESULT");
    assert_eq!(result["content"], "Sunny in Seattle");
    assert_eq!(deltas(&events), json!(["The weather is sunny."]));
}

#[tokio::test]
async fn test_workflow_stream_keeps_unexposed_finalized_results_private() {
    let answer = response(&json!([
        message(
            "assistant",
            &[call("internal_tool", "private-call", json!({}))]
        ),
        message("tool", &[function_result("private-call", "private result")]),
        message("assistant", &[said("Public response")[0].clone()]),
    ]));
    let events = go(&yields(vec![answer])).await;
    assert!(
        !types(&events)
            .iter()
            .any(|kind| kind.starts_with("TOOL_CALL"))
    );
    assert_eq!(deltas(&events), json!(["Public response"]));
}

#[tokio::test]
async fn test_workflow_stream_matches_multiple_finalized_results_by_call_id() {
    let one = call("first_tool", "call-a", json!({"value": "a"}));
    let two = call("second_tool", "call-b", json!({"value": "b"}));
    let answer = response(&json!([
        message("assistant", &[one.clone(), two.clone()]),
        message("tool", &[function_result("call-b", "result-b")]),
        message("tool", &[function_result("call-a", "result-a")]),
    ]));
    let outputs = vec![
        update(&json!([one]), None),
        update(&json!([two]), None),
        answer,
    ];
    let results = of_type(&go(&yields(outputs)).await, "TOOL_CALL_RESULT");
    let pairs = items(&results).map(|it| json!([it["toolCallId"], it["content"]]));
    let pairs = set(&pairs.collect());
    assert_eq!(
        pairs,
        set(&json!([["call-a", "result-a"], ["call-b", "result-b"]]))
    );
}

/// The agent shows the call of the tool, and then asks for the approval.
fn asks_about_weather() -> agent_framework_workflows::ExecutorBuilder {
    let arguments = json!({"city": "Seattle"});
    let shown = update(
        &json!([call("api_getWeather", "weather-call", arguments.clone())]),
        None,
    );
    let question = approval("approval-1", "api_getWeather", "weather-call", &arguments);
    starts("approval_with_streamed_tool", move |ctx| {
        ctx.output(shown.clone());
        ctx.ask_with_id::<_, Content>("approval-1", question.clone());
        async { Ok(()) }
    })
}

#[tokio::test]
async fn test_workflow_run_approval_pause_closes_open_real_tool_call() {
    let events = go(&show(asks_about_weather())).await;
    let real_end = place(&events, "TOOL_CALL_END", "weather-call");
    assert!(place(&events, "TOOL_CALL_START", "weather-call") < real_end);
    let asked = place(&events, "TOOL_CALL_START", "approval-1");
    assert_eq!(events[asked]["toolCallName"], "request_info");
    assert!(real_end < asked);
    let asked_end = place(&events, "TOOL_CALL_END", "approval-1");
    assert!(asked < asked_end && asked_end < place_of(&events, "RUN_FINISHED"));
    calls_balanced(&events);
    assert_eq!(interrupts_in(&events)[0]["id"], "approval-1");
}

#[tokio::test]
async fn test_workflow_run_approval_resume_skips_unmatched_tool_call_end() {
    let workflow = show(asks_about_weather().on_answer(
        |_: Content, answer: Content, ctx: Open| async move {
            if answer.as_approval_response().is_some_and(|it| it.approved) {
                let result = function_result("weather-call", "Sunny in Seattle");
                ctx.output(update(&json!([result]), Some("tool")));
                ctx.output(say("Weather tool approved."));
            } else {
                ctx.output(say("Weather tool rejected."));
            }
            Ok(())
        },
    ));
    let first_run = go(&workflow).await;
    place(&first_run, "TOOL_CALL_END", "weather-call");
    let events = run(
        &workflow,
        &resumes("approval-1", &decision(&first_run, true)),
    )
    .await;
    no_error(&events);
    for kind in ["TOOL_CALL_START", "TOOL_CALL_ARGS", "TOOL_CALL_END"] {
        assert!(!has(ids(&events, kind), "weather-call"));
    }
    assert_eq!(ids(&events, "TOOL_CALL_RESULT"), json!(["weather-call"]));
    let result = first(&events, "TOOL_CALL_RESULT");
    assert!(text(&result["content"]).contains("Sunny"));
}
