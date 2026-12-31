mod caching;
mod contents;
mod scopes;
mod users;

mod test_guid_validation {
    use agent_framework_core::types::Message;

    use crate::support::{Answers, Graph, application, settings, upload};

    async fn is_guid(name: &str) -> bool {
        let processor = Graph::new(Answers::default()).processor(&application(), settings());
        let messages = [Message::user("x").with_author(name)];
        upload(&processor, &messages).await.is_ok()
    }

    #[tokio::test]
    async fn test_valid_guid() {
        assert!(is_guid("12345678-1234-1234-1234-123456789012").await);
        assert!(is_guid("a1b2c3d4-e5f6-4a5b-8c9d-0e1f2a3b4c5d").await);
    }

    #[tokio::test]
    async fn test_invalid_guid() {
        assert!(!is_guid("not-a-guid").await);
        assert!(!is_guid("").await);
    }
}
