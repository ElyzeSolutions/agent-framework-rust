//! The tokens of the agents in a workflow.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, MergeMode, Message, Role, UsageDetails,
};
use agent_framework_testkit::{FakeClient, Reply as Answer};
use agent_framework_workflows::{
    AgentExecutor, Context, DataValue, Executor, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use crate::support::Reply;
use crate::support::flows::{Flows, flow, says, texts};

const REPLACE: Option<MergeMode> = Some(MergeMode::Replace);

fn counts(value: Value) -> UsageDetails {
    serde_json::from_value(value).unwrap()
}

fn usage(value: Value, mode: Option<MergeMode>) -> Content {
    let content = Content::usage(counts(value));
    match mode {
        Some(mode) => content.with_merge_mode(mode),
        None => content,
    }
}

fn tokens(input: i64, output: i64) -> Value {
    json!({"input_token_count": input, "output_token_count": output})
}

fn message(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

fn update(content: Content) -> DataValue {
    DataValue::new(AgentResponseUpdate::new(vec![content]))
}

fn response(messages: Vec<Message>, total: Option<Value>) -> DataValue {
    DataValue::new(AgentResponse {
        messages,
        usage_details: total.map(counts),
        ..AgentResponse::default()
    })
}

/// The answer of a workflow that gives these values.
async fn answer(values: Vec<DataValue>, fails: bool, stream: bool) -> Reply {
    let caller = Flows::new(move || flow(&says(values.clone(), fails))).caller();
    let reply = caller.send("go", json!({"stream": stream})).await;
    let status = if fails { "failed" } else { "completed" };
    assert_eq!(reply.answer()["status"], status, "{reply:?}");
    reply
}

fn assert_tokens(reply: &Reply, input: i64, output: i64) {
    let usage = &reply.answer()["usage"];
    assert_eq!(usage["input_tokens"], input, "{usage}");
    assert_eq!(usage["output_tokens"], output, "{usage}");
}

/// An agent that says its counts one after the other, and then calls `a` when it is `b`.
fn counting_agent(id: &'static str, steps: &'static [(i64, Option<MergeMode>)]) -> Executor {
    let run = move |message: String, ctx: Context<String, AgentResponseUpdate>| async move {
        for (input, mode) in steps {
            let content = usage(tokens(*input, input / 10), *mode);
            ctx.output(AgentResponseUpdate::new(vec![content]));
            tokio::task::yield_now().await;
        }
        if id == "b" {
            ctx.send_to("a", message);
        }
        Ok(())
    };
    Executor::function(id, run).unwrap()
}

fn fanout() -> Workflow {
    let start = |message: String, ctx: Context<String>| async move {
        for target in ["a", "a", "b"] {
            ctx.send_to(target, message.clone());
        }
        Ok(())
    };
    let start = Executor::function("fanout", start).unwrap();
    let a = counting_agent("a", &[(100, None), (250, REPLACE)]);
    let b = counting_agent("b", &[(30, REPLACE), (70, REPLACE)]);
    let build = WorkflowBuilder::new(&start).name("usage");
    let build = build.edge(&start, &a).edge(&start, &b).edge(&b, &a);
    build.build().unwrap()
}

#[tokio::test]
async fn test_workflow_usage_keeps_each_agent_run_when_snapshots_replace() {
    let reply = Flows::new(fanout).caller().say("go").await;
    reply.complete();
    // The agent `a` runs two times in one round and one time in the next one.
    assert_tokens(&reply, 3 * 250 + 70, 3 * 25 + 7);
}

#[tokio::test]
async fn test_workflow_response_uses_total_or_message_usage_once() {
    let cases = [
        (Some(tokens(40, 4)), (40, 4)),
        (Some(tokens(0, 0)), (0, 0)),
        (Some(json!({"input_token_count": 40})), (40, 0)),
        (Some(json!({})), (40, 4)),
        (Some(json!({"input_token_count": null})), (40, 4)),
        (Some(json!({"provider_call_count": 1})), (40, 4)),
        (None, (40, 4)),
    ];
    for (total, (input, output)) in cases {
        for stream in [false, true] {
            let said = message(vec![Content::text("answer"), usage(tokens(40, 4), None)]);
            let values = vec![response(vec![said], total.clone())];
            let reply = answer(values, false, stream).await;
            assert_eq!(texts(&reply.answer()), ["answer"]);
            assert_tokens(&reply, input, output);
        }
    }
}

/// Counts 10 tokens, then gives the value. Its mode decides whether the first tokens still count.
async fn assert_after_ten(value: DataValue, input: i64, output: impl Into<Option<i64>>) {
    let output = output.into();
    for (stream, fails) in [(false, false), (false, true), (true, false), (true, true)] {
        let first = update(usage(tokens(10, 1), REPLACE));
        let reply = answer(vec![first, value.clone()], fails, stream).await;
        let usage = &reply.answer()["usage"];
        assert_eq!(usage["input_tokens"], input, "{usage}");
        if let Some(output) = output {
            assert_eq!(usage["output_tokens"], output, "{usage}");
        }
    }
}

#[tokio::test]
async fn test_workflow_response_total_preserves_message_usage_merge_mode() {
    for (mode, input, output) in [(Some(MergeMode::Append), 30, 3), (REPLACE, 20, 2)] {
        let said = message(vec![usage(tokens(20, 2), mode)]);
        let value = response(vec![said], Some(tokens(20, 2)));
        assert_after_ten(value, input, output).await;
    }
}

#[tokio::test]
async fn test_workflow_response_total_preserves_multi_message_usage_mode() {
    let (append, some) = (
        Some(MergeMode::Append),
        |count| json!({"input_token_count": count}),
    );
    let cases = [
        ([(some(15), REPLACE), (some(5), append)], 20),
        ([(some(15), append), (some(5), REPLACE)], 20),
        ([(some(15), append), (some(5), append)], 30),
        ([(json!({}), REPLACE), (some(20), append)], 30),
    ];
    for (messages, input) in cases {
        let messages = messages.map(|(counts, mode)| message(vec![usage(counts, mode)]));
        let value = response(messages.into(), Some(some(20)));
        assert_after_ten(value, input, None).await;
    }
}

#[tokio::test]
async fn test_workflow_empty_message_usage_does_not_replace_previous_usage() {
    let empty = [
        json!({}),
        json!({"input_token_count": null}),
        json!({"provider_call_count": 1}),
    ];
    for counts in empty {
        let value = DataValue::new(message(vec![usage(counts, REPLACE)]));
        assert_after_ten(value, 10, 1).await;
    }
}

#[tokio::test]
async fn test_workflow_failure_reports_usage_consumed_before_the_failure() {
    let said = || message(vec![usage(tokens(40, 4), None)]);
    let shapes = [
        DataValue::new(said()),
        DataValue::new(vec![said()]),
        response(vec![said()], Some(tokens(40, 4))),
        response(Vec::new(), Some(tokens(40, 4))),
    ];
    for value in shapes {
        assert_tokens(&answer(vec![value], true, false).await, 40, 4);
    }
}

#[tokio::test]
async fn test_workflow_failure_does_not_count_executor_input_usage() {
    let start = || {
        let start = |_: String, ctx: Context<AgentResponse>| async move {
            ctx.send(AgentResponse {
                usage_details: Some(counts(tokens(40, 4))),
                ..AgentResponse::default()
            });
            Ok(())
        };
        let fail = |_: AgentResponse, _: Context| async move {
            Err(crate::support::flows::broken("no more").into())
        };
        let start = Executor::function("start", start).unwrap();
        let fail = Executor::function("fail", fail).unwrap();
        let build = WorkflowBuilder::new(&start).name("input-usage");
        build.edge(&start, &fail).build().unwrap()
    };
    let reply = Flows::new(start).caller().say("go").await;
    reply.assert_failed("Native workflow execution failed.");
    assert_eq!(reply.answer()["usage"], Value::Null);
}

#[tokio::test]
async fn test_workflow_usage_keeps_each_agent_run_within_one_executor_invocation() {
    // Two agents after each other give the same as one agent that an executor runs two times.
    let model = |text: &str, count: i64| {
        let counts = usage(tokens(count, count / 10), REPLACE);
        let answer = agent_framework_testkit::answer(vec![Content::text(text), counts]);
        let client = FakeClient::new([Answer::from(answer)]);
        let agent = agent_framework_agent::ChatAgent::builder(client);
        agent.name("usage").build().unwrap()
    };
    let make = move || {
        let first = AgentExecutor::new(Arc::new(model("run 1", 10))).id("first");
        let second = AgentExecutor::new(Arc::new(model("run 2", 20))).id("second");
        let (first, second) = (first.build().unwrap(), second.build().unwrap());
        let build = WorkflowBuilder::new(&first).name("usage");
        let build = build.output_from([&first, &second]);
        build.edge(&first, &second).build().unwrap()
    };
    let reply = Flows::new(make).caller().say("go").await;
    reply.complete();
    assert_tokens(&reply, 10 + 20, 1 + 2);
}
