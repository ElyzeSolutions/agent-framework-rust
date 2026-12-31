//! A value goes over a step exactly as it is, or the step fails.

use agent_framework_workflows::{Context, Executor};
use serde_json::{Value, json};

use crate::bench::{Bench, single};

/// How the executor gives its value away.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Output,
    State,
}

/// Runs a step that gives this value away, and gives its result.
async fn step<T>(value: T, way: Way) -> Result<Value, String>
where
    T: agent_framework_workflows::WorkflowData + Clone,
{
    let mut bench = Bench::new(move || {
        let value = value.clone();
        let run = move |_: String, ctx: Context<(), T>| {
            let value = value.clone();
            async move {
                if way == Way::Output {
                    ctx.output(value);
                } else {
                    ctx.set_state("value", value)?;
                }
                Ok(())
            }
        };
        single("mapping", &Executor::function("mapper", run).unwrap())
    });
    let turn = bench.start("mapping", "root", json!("go")).await;
    let result = bench
        .activity(turn.only().name(), turn.only().input().clone())
        .await;
    result.map_err(|error| format!("{error:?}"))
}

#[tokio::test]
async fn test_valid_string_keys_preserve_exact_mapping_data() {
    let value = json!({
        "1": "text",
        "": "empty key",
        "世界": "unicode key",
        "nested": {"true": true, "none": null, "items": [{"0": 0}, {}]},
    });
    let result = step(value.clone(), Way::Output).await.unwrap();
    assert_eq!(result["events"][0]["data"]["value"], value);
    let result = step(value.clone(), Way::State).await.unwrap();
    assert_eq!(result["changed"]["value"], value);
}

#[tokio::test]
async fn test_generated_response_still_rejects_nonfinite_values() {
    for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for way in [Way::Output, Way::State] {
            let error = step(vec![number], way).await.unwrap_err();
            assert!(error.contains("must be a finite float"), "{error}");
        }
    }
}
