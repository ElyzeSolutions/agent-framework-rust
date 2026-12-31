//! An agent gives its opinion, and a person decides.

mod test_standalone_workflow_hitl {
    use crate::bench::{Shop, model};
    use crate::reviews::{case, moderation};

    fn shop() -> Shop {
        let client = model(&["The plan: no problem found"]);
        Shop::new("content_moderation", move || moderation(&client))
    }

    #[tokio::test]
    async fn test_hitl_workflow_approval() {
        let shop = shop();
        let (_, outputs) = case(&shop, "The plan", true).await;
        assert_eq!(outputs, ["APPROVED The plan (Looks good.)"]);
        shop.close().await;
    }

    #[tokio::test]
    async fn test_hitl_workflow_rejection() {
        let shop = shop();
        let (_, outputs) = case(&shop, "The plan", false).await;
        assert_eq!(outputs, ["REJECTED The plan (Violates the policy.)"]);
        shop.close().await;
    }
}
