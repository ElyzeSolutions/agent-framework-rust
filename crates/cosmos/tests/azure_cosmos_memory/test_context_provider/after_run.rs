//! What the service keeps of a run.

mod test_after_run {
    use agent_framework_core::types::{JsonMap, Message};
    use agent_framework_cosmos::MemoryTurn;

    use crate::recorder::{over, remember};
    use crate::support::logs::logs_of;
    use crate::test_context_provider::{service, session};

    fn stored(role: &str, content: &str) -> MemoryTurn {
        MemoryTurn {
            user_id: "test-session".into(),
            thread_id: "test-session".into(),
            role: role.into(),
            content: content.into(),
        }
    }

    #[tokio::test]
    async fn test_stores_input_and_response_messages() {
        let recorder = service(|_| {});
        let answer = vec![Message::assistant("Hello! How can I help?")];
        let input = ["Hello assistant".into()];
        remember(&over(&recorder), &session(), input, answer).await;
        let expected = [
            stored("user", "Hello assistant"),
            stored("agent", "Hello! How can I help?"),
        ];
        assert_eq!(recorder.turns(), expected);
    }

    #[tokio::test]
    async fn test_assistant_role_mapped_to_agent() {
        let recorder = service(|_| {});
        let input = [Message::system("Be kind"), "Hi".into()];
        let answer = vec![
            Message::tool(vec!["result".into()]),
            Message::assistant("Hello there"),
        ];
        remember(&over(&recorder), &session(), input, answer).await;
        let roles: Vec<_> = recorder.turns().into_iter().map(|turn| turn.role).collect();
        assert_eq!(roles, ["system", "user", "agent"]);
    }

    #[tokio::test]
    async fn test_uses_custom_user_and_thread_ids() {
        let recorder = service(|_| {});
        let session = session();
        let state = JsonMap::from_iter([
            ("user_id".to_owned(), "user-456".into()),
            ("thread_id".to_owned(), "thread-789".into()),
        ]);
        session.set("cosmos_memory", state);
        remember(&over(&recorder), &session, ["test".into()], vec![]).await;
        let turn = recorder.turns().remove(0);
        assert_eq!(
            (turn.user_id.as_str(), turn.thread_id.as_str()),
            ("user-456", "thread-789")
        );
    }

    #[tokio::test]
    async fn test_skips_empty_messages() {
        let recorder = service(|_| {});
        let input = ["".into(), "Valid message".into()];
        remember(&over(&recorder), &session(), input, vec![]).await;
        assert_eq!(recorder.turns(), [stored("user", "Valid message")]);
    }

    #[tokio::test]
    async fn test_skips_whitespace_only_messages() {
        let recorder = service(|_| {});
        let input = ["   ".into(), "  Trimmed message  ".into()];
        let answer = vec![Message::assistant("\n\t ")];
        remember(&over(&recorder), &session(), input, answer).await;
        assert_eq!(recorder.turns(), [stored("user", "Trimmed message")]);
    }

    #[test]
    fn test_storage_failure_logs_warning() {
        let recorder = service(|service| service.storage = Err("Storage failed"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let input = ["test".into(), "second".into()];
        let memory = over(&recorder);
        let session = session();
        let work = || runtime.block_on(remember(&memory, &session, input, vec![]));
        let ((), logs) = logs_of(work);
        assert_eq!(logs.len(), 1);
        assert!(
            logs[0].contains("Failed to store conversation turns"),
            "{logs:?}"
        );
        // The first error ends it.
        assert_eq!(recorder.turns().len(), 1);
    }
}
