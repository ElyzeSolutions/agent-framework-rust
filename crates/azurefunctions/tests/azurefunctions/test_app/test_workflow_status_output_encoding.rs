use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_workflows::{Context, DataType, Executor, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::stage::{single, stage};

/// The output of a workflow that gives this value, as the route shows it.
async fn shown<T: WorkflowData + Clone + Sync>(value: T) -> Value {
    let host = stage(move || {
        let value = value.clone();
        let run = move |_: Value, ctx: Context<(), T>| {
            ctx.output(value.clone());
            async { Ok(()) }
        };
        single("orders", &Executor::function("end", run).unwrap())
    });
    host.run_root("orders", &json!("go")).await;
    let body = host.root("orders").await;
    assert_eq!(body["runtimeStatus"], "Completed", "{body}");
    body["output"][0].clone()
}

#[tokio::test]
async fn test_encodes_framework_model_via_to_dict() {
    let answer = AgentResponse::new(vec![Message::assistant("hello")]);
    let expected = serde_json::to_value(&answer).unwrap();

    let output = shown(answer).await;

    assert_eq!(output, expected);
    assert!(output.to_string().contains("hello"));
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Decision {
    approved: bool,
    note: String,
}

impl WorkflowData for Decision {
    fn data_type() -> DataType {
        DataType::named("decision")
    }
}

#[tokio::test]
async fn test_encodes_dataclass_via_asdict() {
    let decision = Decision {
        approved: true,
        note: "ok".to_owned(),
    };
    assert_eq!(
        shown(decision).await,
        json!({"approved": true, "note": "ok"})
    );
}
