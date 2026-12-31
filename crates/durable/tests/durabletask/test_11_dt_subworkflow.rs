//! An inner workflow with an agent gives its result to the outer one.

mod test_subworkflow_composition {
    use agent_framework_workflows::{Context, Executor, SubWorkflow, WorkflowBuilder};

    use crate::bench::{Shop, model, node, pass};

    async fn report(review: &str, opinion: &str) -> Vec<String> {
        let client = model(&[opinion]);
        let shop = Shop::new("review_pipeline", move || {
            let (first, agent) = (pass("clean"), node("analyst", &client));
            let inner = WorkflowBuilder::new(&first).name("sentiment_analysis");
            let inner = inner.edge(&first, &agent).output_from([&agent]);
            let sub = SubWorkflow::new("sentiment_sub", &inner.build().unwrap());
            let (intake, sub) = (pass("intake"), sub.build().unwrap());
            let run = |found: agent_framework_core::types::AgentResponse,
                       ctx: Context<(), String>| async move {
                ctx.output(format!("Report: {}", found.text()));
                Ok(())
            };
            let reporter = Executor::function("reporter", run).unwrap();
            let build = WorkflowBuilder::new(&intake)
                .name("review_pipeline")
                .output_from([&reporter]);
            build.chain([&intake, &sub, &reporter]).build().unwrap()
        });
        let run = shop.client.start(review).await.unwrap();
        let outputs = shop.texts(&run).await;
        shop.close().await;
        outputs
    }

    #[tokio::test]
    async fn test_positive_review_runs_through_subworkflow() {
        let outputs = report("I love this machine.", "sentiment: good").await;
        assert_eq!(outputs, ["Report: sentiment: good"]);
    }

    #[tokio::test]
    async fn test_negative_review_runs_through_subworkflow() {
        let outputs = report("It stopped after two weeks.", "sentiment: bad").await;
        assert_eq!(outputs, ["Report: sentiment: bad"]);
    }
}
