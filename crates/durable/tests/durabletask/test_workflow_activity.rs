//! One executor as an activity: what it gets, and which changes of the shared state it reports.

use agent_framework_core::types::Result;
use agent_framework_durable::workflow::WorkflowPlace;
use agent_framework_workflows::{Context, DataType, Executor, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bench::{Bench, Notes, single};

type Change = fn(&Context) -> Result<()>;

/// Runs an executor that does this with the shared state.
async fn run(state: Value, change: Change) -> Value {
    let mut bench = Bench::new(move || {
        let run = move |_: String, ctx: Context| async move { Ok(change(&ctx)?) };
        single("state", &Executor::function("test-exec", run).unwrap())
    });
    let turn = bench.start("state", "root", json!("test")).await;
    let mut input = turn.only().input().clone();
    input["state"] = state;
    let result = bench.activity(turn.only().name(), input).await;
    result.unwrap()
}

mod test_execute_workflow_activity_state_diff {
    use serde_json::{Value, json};

    use super::run;

    #[tokio::test]
    async fn test_nested_dict_mutation_detected() {
        let state = json!({"Local.config": {"code": "", "enabled": false}, "simple_key": "v"});
        let result = run(state, |ctx| {
            let mut config: Value = ctx.get_state("Local.config")?.unwrap_or_default();
            config["code"] = json!("SOMECODEXXX");
            config["enabled"] = json!(true);
            ctx.set_state("Local.config", config)
        });
        let expected = json!({"Local.config": {"code": "SOMECODEXXX", "enabled": true}});
        assert_eq!(result.await["changed"], expected);
    }

    #[tokio::test]
    async fn test_new_key_in_nested_dict_detected() {
        let result = run(json!({"Local.data": {"existing": "value"}}), |ctx| {
            let mut data: Value = ctx.get_state("Local.data")?.unwrap_or_default();
            data["code"] = json!("NEW_CODE");
            ctx.set_state("Local.data", data)
        });
        let expected = json!({"Local.data": {"existing": "value", "code": "NEW_CODE"}});
        assert_eq!(result.await["changed"], expected);
    }

    #[tokio::test]
    async fn test_nested_list_mutation_detected() {
        let result = run(json!({"Local.items": [1, 2, 3]}), |ctx| {
            let mut items: Vec<i64> = ctx.get_state("Local.items")?.unwrap_or_default();
            items.push(4);
            ctx.set_state("Local.items", items)
        });
        assert_eq!(
            result.await["changed"],
            json!({"Local.items": [1, 2, 3, 4]})
        );
    }

    #[tokio::test]
    async fn test_new_top_level_key_detected() {
        let result = run(json!({"existing": "value"}), |ctx| {
            ctx.set_state("Local.code", "SOMECODEXXX")
        });
        assert_eq!(
            result.await["changed"],
            json!({"Local.code": "SOMECODEXXX"})
        );
    }

    #[tokio::test]
    async fn test_unchanged_state_produces_empty_diff() {
        let state = json!({"Local.config": {"code": "existing", "enabled": true}});
        let result = run(state, |_| Ok(())).await;
        assert_eq!(
            (&result["changed"], &result["deleted"]),
            (&Value::Null, &Value::Null)
        );
    }

    #[tokio::test]
    async fn test_deleted_key_reported() {
        let state = json!({"to_remove": "value", "keep": "value"});
        let result = run(state, |ctx| ctx.delete_state("to_remove")).await;
        assert_eq!(result["deleted"], json!(["to_remove"]));
        assert_eq!(result["changed"], Value::Null);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct ApprovalRequest {
    prompt: String,
}

impl WorkflowData for ApprovalRequest {
    fn data_type() -> DataType {
        DataType::named("approval_request")
    }
}

#[tokio::test]
async fn test_hitl_response_handler_receives_typed_original_request() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || {
        let notes = kept.clone();
        let gate = Executor::builder("review-gate")
            .on(|prompt: String, ctx: Context| {
                ctx.ask_with_id::<ApprovalRequest, String>("request-1", ApprovalRequest { prompt });
                async { Ok(()) }
            })
            .on_answer(
                move |question: ApprovalRequest, answer: String, _: Context| {
                    notes.add(format!("{question:?}={answer}"));
                    async { Ok(()) }
                },
            );
        single("review", &gate.build().unwrap())
    });
    bench.run("review", "root", json!("Approve this?")).await;
    let turn = bench.answer("root", "request-1", json!("approved")).await;
    bench.go_on("root", turn).await;
    let expected = r#"ApprovalRequest { prompt: "Approve this?" }=approved"#;
    assert_eq!(notes.all(), [expected]);
}

mod test_execute_workflow_activity_host_metadata {
    use serde_json::json;

    use super::{Bench, Context, Executor, WorkflowPlace, single};

    #[tokio::test]
    async fn test_host_context_surfaced_on_runner_context() {
        let mut bench = Bench::new(|| {
            let run = |_: String, ctx: Context<(), String>| async move {
                let values = ctx.values()?;
                let place = values.get::<WorkflowPlace>().unwrap();
                ctx.output(format!(
                    "{}/{}/{}",
                    place.workflow, place.instance, place.path
                ));
                Ok(())
            };
            single("moderation", &Executor::function("test-exec", run).unwrap())
        });
        let turn = bench.run("moderation", "abc123", json!("test")).await;
        assert_eq!(turn.texts(), ["moderation/abc123/"]);
    }
}
