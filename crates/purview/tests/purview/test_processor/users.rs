//! Which person a message belongs to.

use agent_framework_core::types::Message;
use agent_framework_purview::Verdict;
use serde_json::Value;

use crate::support::{Answers, Graph, application, settings, upload_as};

const A: &str = "66666666-6666-6666-6666-666666666666";
const B: &str = "77777777-7777-7777-7777-777777777777";
const OTHER: &str = "11111111-1111-1111-1111-111111111111";

async fn check(claims: &Value, given: Option<&str>, messages: &[Message]) -> (Verdict, Graph) {
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(claims, settings());
    let verdict = upload_as(&processor, messages, given).await.unwrap();
    (verdict, graph)
}

/// The person that the check found. The credential is the one of an application.
async fn found(given: Option<&str>, messages: &[Message]) -> String {
    let (verdict, graph) = check(&application(), given, messages).await;
    let user = verdict.user_id.unwrap();
    assert!(graph.users().contains(&user));
    user
}

async fn refused(given: Option<&str>, messages: &[Message]) {
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(&application(), settings());
    let error = upload_as(&processor, messages, given).await.unwrap_err();
    assert!(error.to_string().contains("No user id"), "{error}");
    assert_eq!(graph.0.paths(), Vec::<String>::new());
}

mod test_scoped_content_processor {
    use super::*;

    #[tokio::test]
    async fn test_map_messages_with_user_id_in_additional_properties() {
        let messages = [Message::user("Test message").with_property("user_id", A)];
        assert_eq!(found(None, &messages).await, A);
    }

    #[tokio::test]
    async fn test_map_messages_with_provided_user_id_fallback() {
        assert_eq!(found(Some(B), &[Message::user("Test message")]).await, B);
    }

    #[tokio::test]
    async fn test_map_messages_raises_when_no_user_id() {
        refused(None, &[Message::user("Test message")]).await;
    }
}

mod test_user_id_resolution {
    use agent_framework_purview::PurviewSettings;

    use super::*;
    use crate::support::person;

    #[tokio::test]
    async fn test_user_id_from_token_when_no_other_source() {
        let graph = Graph::new(Answers::default());
        let processor = graph.processor(&person(OTHER), PurviewSettings::new("Test App"));
        let verdict = upload_as(&processor, &[Message::user("Test")], None).await;
        assert_eq!(verdict.unwrap().user_id.as_deref(), Some(OTHER));
    }

    #[tokio::test]
    async fn test_user_id_from_token_takes_priority_over_additional_properties() {
        let messages = [Message::user("Test").with_property("user_id", A)];
        let (verdict, graph) = check(&person(OTHER), None, &messages).await;
        assert_eq!(verdict.user_id.as_deref(), Some(OTHER));
        assert_eq!(graph.users(), [OTHER]);
    }

    #[tokio::test]
    async fn test_user_id_from_author_name_as_fallback() {
        assert_eq!(
            found(None, &[Message::user("Test").with_author(A)]).await,
            A
        );
    }

    #[tokio::test]
    async fn test_author_name_ignored_if_not_valid_guid() {
        refused(None, &[Message::user("Test").with_author("John Doe")]).await;
    }

    #[tokio::test]
    async fn test_provided_user_id_used_as_last_resort() {
        assert_eq!(found(Some(A), &[Message::user("Test")]).await, A);
    }

    #[tokio::test]
    async fn test_invalid_provided_user_id_ignored() {
        refused(Some("not-a-guid"), &[Message::user("Test")]).await;
    }

    #[tokio::test]
    async fn test_unresolvable_user_id_blocks_processing() {
        refused(None, &[Message::user("ssn 120-98-1437")]).await;
    }

    #[tokio::test]
    async fn test_multiple_messages_same_user_id() {
        let messages = [
            Message::user("First").with_property("user_id", A),
            Message::assistant("Response"),
            Message::user("Second"),
        ];
        let (verdict, graph) = check(&application(), None, &messages).await;
        assert_eq!(verdict.user_id.as_deref(), Some(A));
        assert_eq!(graph.users(), [A, A, A]);
    }

    #[tokio::test]
    async fn test_each_message_uses_its_own_user_id() {
        let messages = [
            Message::system("System"),
            Message::user("From A")
                .with_author("Not a GUID")
                .with_property("user_id", A),
            Message::assistant("Reply to A"),
            Message::user("From A again").with_author(A),
            Message::user("From B").with_property("user_id", B),
            Message::assistant("Reply to B"),
        ];
        let (verdict, graph) = check(&application(), None, &messages).await;
        assert_eq!(verdict.user_id.as_deref(), Some(B));
        assert_eq!(graph.users(), [A, A, A, A, B, B]);
    }

    #[tokio::test]
    async fn test_user_id_property_takes_priority_over_author_name() {
        let message = Message::user("Test")
            .with_author(B)
            .with_property("user_id", A);
        assert_eq!(found(None, &[message]).await, A);
    }

    #[tokio::test]
    async fn test_override_user_id_applies_to_all_messages() {
        let messages = [
            Message::user("A").with_property("user_id", A),
            Message::user("B").with_author(B),
        ];
        for (claims, given) in [(person(OTHER), None), (application(), Some(OTHER))] {
            let (verdict, graph) = check(&claims, given, &messages).await;
            assert_eq!(verdict.user_id.as_deref(), Some(OTHER));
            assert_eq!(graph.users(), [OTHER, OTHER]);
        }
    }
}
