//! The JSON of a client as the first message.

use agent_framework_workflows::{
    Context, DataType, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Submission {
    content_id: String,
    title: String,
}

impl WorkflowData for Submission {
    fn data_type() -> DataType {
        DataType::named("submission")
    }
}

fn starts_with<T: WorkflowData + Serialize>() -> Workflow {
    let run = |first: T, ctx: Context<(), String>| {
        ctx.output(serde_json::to_string(&first).unwrap());
        async { Ok(()) }
    };
    let start = Executor::function("start", run).unwrap();
    WorkflowBuilder::new(&start).name("typed").build().unwrap()
}

mod test_coerce_initial_input {
    use serde_json::{Value, json};

    use super::{Submission, starts_with};
    use crate::bench::{Bench, model, node, single};

    async fn first<T: super::WorkflowData + serde::Serialize>(input: Value) -> Value {
        let mut bench = Bench::new(starts_with::<T>);
        let turn = bench.run("typed", "root", input).await;
        serde_json::from_str(&turn.texts()[0]).unwrap()
    }

    async fn asked(input: Value) -> Value {
        let client = model(&["done"]);
        let mut bench = Bench::new(move || single("typed", &node("agent", &client)));
        bench.run("typed", "root", input).await;
        bench.asked[0].1["message"].clone()
    }

    #[tokio::test]
    async fn test_str_start_passes_string_through() {
        assert_eq!(first::<String>(json!("hello world")).await, "hello world");
    }

    #[tokio::test]
    async fn test_dataclass_start_reconstructs_from_dict() {
        let input = json!({"content_id": "x", "title": "T"});
        assert_eq!(first::<Submission>(input.clone()).await, input);
    }

    #[tokio::test]
    async fn test_str_start_leaves_dict_unchanged() {
        // It stays a map, and the executor takes no maps. So the run fails, and nobody makes a text of it.
        let mut bench = Bench::new(starts_with::<String>);
        let turn = bench.run("typed", "root", json!({"content_id": "x"})).await;
        assert!(
            turn.failure().contains("'start' cannot take the input"),
            "{turn:?}"
        );
        assert_eq!(bench.steps, [""; 0]);
        // An executor for all values gets it as it is.
        let input = json!({"content_id": "x"});
        assert_eq!(first::<Value>(input.clone()).await, input);
    }

    #[tokio::test]
    async fn test_agent_start_passes_string_through() {
        assert_eq!(asked(json!("draft this email")).await, "draft this email");
    }

    #[tokio::test]
    async fn test_agent_start_stringifies_dict() {
        assert_eq!(asked(json!({"email": "hi"})).await, r#"{"email":"hi"}"#);
    }

    #[tokio::test]
    async fn test_pickle_marker_injection_is_neutralized() {
        // The mark is an unknown field, and no program reads it.
        let input =
            json!({"__pickled__": "<crafted-base64-payload>", "content_id": "x", "title": "T"});
        assert_eq!(
            first::<Submission>(input).await,
            json!({"content_id": "x", "title": "T"})
        );
    }
}
