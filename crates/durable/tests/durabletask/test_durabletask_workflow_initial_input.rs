//! The input of a client for an executor that takes several types.

use agent_framework_workflows::{Context, Executor};
use serde_json::{Value, json};

use crate::bench::{Bench, single};

#[tokio::test]
async fn test_regular_union_initial_input_is_preserved() {
    let mut bench = Bench::new(|| {
        let start = Executor::builder("start")
            .on(|_: String, ctx: Context<(), String>| {
                ctx.output("text".to_owned());
                async { Ok(()) }
            })
            .on(|message: Value, ctx: Context<(), String>| {
                ctx.output(message.to_string());
                async { Ok(()) }
            });
        single("union", &start.build().unwrap())
    });
    for (input, output) in [
        (json!({"message": "hello"}), r#"{"message":"hello"}"#),
        (json!("hello"), "text"),
        (Value::Null, "null"),
    ] {
        assert_eq!(bench.run("union", "root", input).await.texts(), [output]);
    }
}
