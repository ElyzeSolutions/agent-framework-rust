//! Each form of an input, and the limit of the rounds.

use super::{LIMIT, alone};
use crate::common::{outputs, pairs, streamed};

mod test_conversation_handling {
    use agent_framework_core::types::Message;
    use agent_framework_orchestrations::{GroupChatBuilder, GroupChatState};
    use agent_framework_testkit::in_time;
    use agent_framework_workflows::WorkflowData;

    use super::*;
    use crate::common::echo;

    #[tokio::test]
    async fn test_handle_empty_conversation_raises_error() {
        let run = alone().build().unwrap().run(Vec::<Message>::new());
        let error = in_time(run).await.unwrap_err();
        let expected = "At least one Message is required to start the group chat workflow.";
        assert!(error.message().contains(expected), "{error}");
    }

    /// The function sees exactly these messages.
    async fn check(input: impl WorkflowData, expected: Vec<Message>) {
        let builder = GroupChatBuilder::new([echo("agent")]).max_rounds(1);
        let builder = builder.select(move |state: GroupChatState| {
            assert_eq!(*state.conversation, expected);
            async { Ok("agent".to_owned()) }
        });
        let events = streamed(builder.build().unwrap().run(input)).await;
        let expected = [("group_chat_orchestrator", LIMIT)];
        assert_eq!(outputs(&events), pairs(&expected));
    }

    #[tokio::test]
    async fn test_handle_string_input() {
        check("test string".to_owned(), vec![Message::user("test string")]).await;
    }

    #[tokio::test]
    async fn test_handle_chat_message_input() {
        let message = Message::user("test message").with_id("m1");
        check(message.clone(), vec![message]).await;
    }

    #[tokio::test]
    async fn test_handle_conversation_list_input() {
        let messages = vec![
            Message::system("system message"),
            Message::user("user message"),
        ];
        check(messages.clone(), messages).await;
    }
}

mod test_round_limit_enforcement {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use agent_framework_orchestrations::GroupChatBuilder;

    use super::*;
    use crate::common::echo;

    #[tokio::test]
    async fn test_round_limit_in_apply_directive() {
        let workflow = alone().max_rounds(1).build().unwrap();
        let events = streamed(workflow.run("test".to_owned())).await;
        let expected = [("group_chat_orchestrator", LIMIT)];
        assert_eq!(outputs(&events), pairs(&expected));
    }

    /// After the last answer, nobody asks for the next speaker any more.
    #[tokio::test]
    async fn test_round_limit_in_ingest_participant_message() {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        let builder = GroupChatBuilder::new([echo("agent")]).max_rounds(1);
        let builder = builder.select(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            async { Ok("agent".to_owned()) }
        });
        let events = streamed(builder.build().unwrap().run("test".to_owned())).await;
        assert_eq!(outputs(&events).len(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
