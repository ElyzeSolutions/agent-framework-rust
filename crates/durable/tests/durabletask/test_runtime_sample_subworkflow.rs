//! The example of a review that an inner workflow with an agent judges.

use agent_framework_workflows::{
    AgentExecutorResponse, Context, Executor, SubWorkflow, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use crate::bench::{Bench, model, node, seen, wire_ids};

fn sample(client: &agent_framework_testkit::FakeClient) -> Workflow {
    let intake = Executor::function("intake", |review: String, ctx: Context<String>| {
        ctx.send(review.trim().to_owned());
        async { Ok(()) }
    });
    let format = |answer: AgentExecutorResponse, ctx: Context<(), String>| async move {
        let value: Value = serde_json::from_str(&answer.agent_response.text())?;
        let percent = value["confidence"].as_f64().unwrap_or_default() * 100.0;
        let sentiment = value["sentiment"].as_str().unwrap_or_default();
        ctx.output(format!("{sentiment} (confidence {percent:.0}%)"));
        Ok(())
    };
    let report = |text: String, ctx: Context<(), String>| {
        ctx.output(format!("Review analysis complete -> sentiment: {text}"));
        async { Ok(()) }
    };
    let agent = node("SentimentAgent", client);
    let format = Executor::function("sentiment_formatter", format).unwrap();
    let inner = WorkflowBuilder::new(&agent)
        .name("sentiment_analysis")
        .output_from([&format]);
    let inner = inner.edge(&agent, &format).build().unwrap();
    let sub = SubWorkflow::new("sentiment_sub", &inner).build().unwrap();
    let (intake, report) = (
        intake.unwrap(),
        Executor::function("reporter", report).unwrap(),
    );
    let build = WorkflowBuilder::new(&intake)
        .name("review_pipeline")
        .output_from([&report]);
    build.chain([&intake, &sub, &report]).build().unwrap()
}

#[tokio::test]
async fn test_real_sample_subworkflow_completes_through_registered_hosts() {
    for (review, answer, expected) in [
        (
            "Absolutely love this machine.",
            r#"{"sentiment": "positive", "confidence": 0.95}"#,
            "positive (confidence 95%)",
        ),
        (
            "  It broke after a week.\n",
            r#"{"sentiment": "negative", "confidence": 0.8}"#,
            "negative (confidence 80%)",
        ),
    ] {
        let client = model(&[answer]);
        let kept = client.clone();
        let mut bench = Bench::new(move || sample(&kept));
        let turn = bench.run("review_pipeline", "root", json!(review)).await;
        assert_eq!(
            turn.texts(),
            [format!("Review analysis complete -> sentiment: {expected}")]
        );
        let steps = [
            "dafx-review_pipeline-intake",
            "dafx-sentiment_analysis-sentiment_formatter",
            "dafx-review_pipeline-reporter",
        ];
        assert_eq!(bench.steps, steps);
        assert_eq!(seen(&client), [[format!("user:{}", review.trim())]]);
        let [(entity, request)] = &*bench.asked else {
            panic!("one request: {:?}", bench.asked);
        };
        assert!(
            entity.starts_with("@dafx-sentiment_analysis-sentimentagent@"),
            "{entity}"
        );
        assert_eq!(request["message"], review.trim());
        assert_eq!(wire_ids(request).len(), 1);
    }
}
