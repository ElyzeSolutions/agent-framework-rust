//! What the workflow gets: the messages, the values of the client and the thread for the spans.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiWorkflow, RequestFacts};
use agent_framework_core::Values;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::Message;
use agent_framework_testkit::{FakeClient, Recorder};
use agent_framework_workflows::{AgentExecutor, Executor, WorkflowBuilder};

use crate::support::workflow::{Open, alone, run, run_as};
use crate::support::*;

type Seen = Arc<Mutex<Option<(Vec<Message>, Value, bool)>>>;

/// A workflow that writes down its messages, its values, and if it gives each part at once.
fn watched() -> (AgUiWorkflow, Seen) {
    let seen = Seen::default();
    let out = Arc::clone(&seen);
    let start = Executor::builder("start").on(move |messages: Vec<Message>, ctx: Open| {
        let values = ctx.values().unwrap().all_json().clone();
        *out.lock().unwrap() = Some((messages, json!(values), ctx.is_streaming()));
        async { Ok(()) }
    });
    (AgUiWorkflow::new(alone(start)), seen)
}

/// The values that the workflow gets for this request.
async fn values_for(name: &str, props: Option<Value>) -> Value {
    let (workflow, seen) = watched();
    let mut input = user("hello");
    if let Some(props) = props {
        input[name] = props;
    }
    let events = run(&workflow, &input).await;
    bookends(&events);
    no_error(&events);
    let (_, values, is_streaming) = seen.lock().unwrap().take().unwrap();
    assert!(is_streaming);
    values
}

#[tokio::test]
async fn test_workflow_run_accepts_multimodal_input_messages() {
    let (workflow, seen) = watched();
    let source = json!({
        "type": "url",
        "url": "https://example.com/diagram.png",
        "mimeType": "image/png",
    });
    let parts = json!([
        {"type": "text", "text": "Please analyze this image"},
        {"type": "image", "source": source},
    ]);
    let input = json!({"messages": [{"role": "user", "content": parts}]});
    let events = run(&workflow, &input).await;
    bookends(&events);
    no_error(&events);
    let (messages, ..) = seen.lock().unwrap().take().unwrap();
    let messages = as_json(messages);
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["role"], "user");
    let contents = &messages[0]["contents"];
    assert_eq!(each(contents, "type"), json!(["text", "uri"]));
    assert_eq!(contents[0]["text"], "Please analyze this image");
    assert_eq!(contents[1]["uri"], "https://example.com/diagram.png");
}

#[tokio::test]
async fn test_workflow_run_passes_forwarded_props_as_function_invocation_kwargs() {
    let props = json!({"custom_flag": true, "source": "copilotkit"});
    let values = values_for("forwarded_props", Some(props.clone())).await;
    assert_eq!(values, json!({"forwarded_props": props}));
}

#[tokio::test]
async fn test_workflow_run_omits_function_invocation_kwargs_when_no_forwarded_props() {
    assert_eq!(values_for("forwarded_props", None).await, json!({}));
}

#[tokio::test]
async fn test_workflow_run_accepts_camel_case_forwarded_props() {
    let props = json!({"source": "frontend"});
    let values = values_for("forwardedProps", Some(props.clone())).await;
    assert_eq!(values, json!({"forwarded_props": props}));
}

#[tokio::test]
async fn test_workflow_run_passes_empty_dict_forwarded_props() {
    let values = values_for("forwarded_props", Some(json!({}))).await;
    assert_eq!(values, json!({"forwarded_props": {}}));
}

#[tokio::test]
async fn test_workflow_run_stream_true_always_passed() {
    values_for("forwarded_props", Some(json!({"key": "val"}))).await;
}

#[tokio::test]
async fn test_workflow_and_agent_spans_use_supplied_agui_thread_id() {
    for name in [None, Some("customer_support_pipeline")] {
        let recording = Recorder::start();
        let telemetry = recording.telemetry(&[]).unwrap();
        let of_service = |text: &str| {
            reply(&[json!({"contents": said(text), "conversation_id": "provider-conversation"})])
        };
        let replies = ["Reply 1", "Reply 2", "Reply 3"].map(of_service);
        let agent = chat_agent(&FakeClient::new(replies), NO_TOOLS);
        let agent = AgentExecutor::new(Arc::new(agent))
            .id("workflow-agent")
            .build()
            .unwrap();
        let builder = WorkflowBuilder::new(&agent).output_from_all();
        let builder = match name {
            Some(name) => builder.name(name),
            None => builder,
        };
        let workflow = AgUiWorkflow::new(builder.build().unwrap());
        let context = || RequestFacts::new().values(Values::new().with(telemetry.clone()));
        for number in 1..=2 {
            let mut input = user_in("ag-ui-workflow-thread", &format!("Turn {number}"));
            let run_id = json!(format!("run-{number}"));
            input["run_id"] = run_id.clone();
            let events = run_as(&workflow, &input, context()).await;
            for kind in ["RUN_STARTED", "RUN_FINISHED"] {
                let event = first(&events, kind);
                assert_eq!(event["threadId"], "ag-ui-workflow-thread");
                assert_eq!(event["runId"], run_id);
            }
        }
        let title = name.map_or("invoke_workflow".to_owned(), |name| {
            format!("invoke_workflow {name}")
        });
        let spans = recording.spans();
        for operation in ["invoke_agent", "chat"] {
            let of_operation = spans
                .iter()
                .filter(|span| span.get(names::OPERATION).as_deref() == Some(operation));
            let ids: Vec<_> = of_operation
                .map(|span| span.get(names::CONVERSATION_ID))
                .collect();
            assert_eq!(
                ids,
                [
                    Some("ag-ui-workflow-thread".to_owned()),
                    Some("ag-ui-workflow-thread".to_owned())
                ]
            );
        }
        let of_workflow = spans.iter().filter(|span| span.name == title);
        let ids: Vec<_> = of_workflow
            .map(|span| {
                assert_eq!(span.get("gen_ai.workflow.name").as_deref(), name);
                span.get(names::CONVERSATION_ID)
            })
            .collect();
        assert_eq!(
            ids,
            [
                Some("ag-ui-workflow-thread".to_owned()),
                Some("ag-ui-workflow-thread".to_owned())
            ]
        );

        // Without an id of the client the spans have the one of the service.
        let before = spans.len();
        no_error(&run_as(&workflow, &user("Provider fallback"), context()).await);
        let spans = recording.spans().split_off(before);
        let agent = spans
            .iter()
            .find(|span| span.get(names::OPERATION).as_deref() == Some("invoke_agent"));
        let id = agent.unwrap().get(names::CONVERSATION_ID);
        assert_eq!(id.as_deref(), Some("provider-conversation"));
        let of_workflow = spans.iter().find(|span| span.name == title).unwrap();
        assert_eq!(of_workflow.get(names::CONVERSATION_ID), None);
    }
}
