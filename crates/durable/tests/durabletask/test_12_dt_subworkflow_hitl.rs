//! A question inside of an inner workflow. The caller sees it at the outer run and answers it there.

mod test_subworkflow_hitl {
    use agent_framework_workflows::{SubWorkflow, WorkflowBuilder};

    use crate::bench::{Shop, single, sink};
    use crate::reviews::{article, case, gate, router};

    fn shop() -> Shop {
        Shop::new("moderation_pipeline", || {
            let inner = single("human_review", &gate("review_gate"));
            let sub = SubWorkflow::new("review_sub", &inner).build().unwrap();
            let (intake, end) = (router("intake"), sink("publish"));
            let build = WorkflowBuilder::new(&intake)
                .name("moderation_pipeline")
                .output_from([&end]);
            build.chain([&intake, &sub, &end]).build().unwrap()
        })
    }

    #[tokio::test]
    async fn test_nested_request_id_is_qualified_with_ordinal() {
        let shop = shop();
        let run = shop.client.start(article("The plan")).await.unwrap();
        let open = shop.question(&run).await;
        let rest = open.request_id.strip_prefix("review_sub~0~");
        assert!(rest.is_some_and(|rest| !rest.is_empty()), "{open:?}");
        assert_eq!(open.source_executor_id, "review_gate");
        assert_eq!(shop.client.requests(&run).await.unwrap().len(), 1);
        shop.close().await;
    }

    #[tokio::test]
    async fn test_nested_hitl_approval() {
        let shop = shop();
        let (_, outputs) = case(&shop, "The plan", true).await;
        assert_eq!(outputs, ["APPROVED The plan (Looks good.)"]);
        shop.close().await;
    }

    #[tokio::test]
    async fn test_nested_hitl_rejection() {
        let shop = shop();
        let (_, outputs) = case(&shop, "Get rich quick", false).await;
        assert_eq!(outputs, ["REJECTED Get rich quick (Violates the policy.)"]);
        shop.close().await;
    }
}
