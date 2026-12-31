//! What stays when there are too many messages.

mod test_redis_history_provider_redis_key {
    use agent_framework_core::{ChatOptions, ChatRequest, HistoryStore};
    use agent_framework_openai::client::OpenAiChatClient;
    use agent_framework_types::{ErrorKind, Message, ReasoningContent, Role};

    use crate::support::Fake;
    use crate::support::server::{Trouble, words};
    use crate::support::talk::{
        KEY, answers, approves, asks, batch, call_of, calls, keeping, load, s1, save, texts,
    };

    /// Saves these messages with a limit. The result is the place of the first one that stays.
    async fn cut(limit: usize, messages: &[Message]) -> Option<usize> {
        let fake = Fake::new().await;
        save(&keeping(&fake, limit), messages).await;
        let trims = fake.texts("LTRIM");
        assert!(trims.len() < 2);
        let trim = trims.first()?;
        let start = trim.strip_prefix(&format!("LTRIM {KEY} ")).unwrap();
        let first = start.strip_suffix(" -1").unwrap().parse().unwrap();
        assert_eq!(fake.list(KEY).len(), messages.len() - first);
        Some(first)
    }

    fn says(text: &str) -> Message {
        Message::assistant(text)
    }

    /// The client of a strict service writes the request. It refuses a call without its reasoning.
    fn assert_a_model_takes(messages: &[Message]) {
        let mut messages = messages.to_vec();
        messages.push(Message::user("follow up"));
        let options = ChatOptions {
            store: Some(false),
            ..ChatOptions::default()
        };
        let client = OpenAiChatClient::builder().model("test-model");
        let client = client.api_key("test-key").build().unwrap();
        let body = client.prepare(&ChatRequest::new(messages, options));
        assert_eq!(body.unwrap().to_json().unwrap()["store"], false);
    }

    #[tokio::test]
    async fn test_trim_does_not_orphan_tool_result() {
        let history = [calls("c1"), answers("c1", "ok"), Message::user("hi")];
        assert_eq!(cut(2, &history).await, Some(2));
    }

    #[tokio::test]
    async fn test_trim_keeps_a_retained_approval_request_and_response_pair() {
        let request = Message::new(Role::ASSISTANT, vec![call_of("c1"), asks("c1")]);
        assert_eq!(cut(2, &[request, approves("c1")]).await, None);
    }

    #[tokio::test]
    async fn test_trim_drops_approval_response_when_its_request_is_cut() {
        let request = Message::new(Role::ASSISTANT, vec![call_of("c1"), asks("c1")]);
        let history = [request, approves("c1"), says("done")];
        assert_eq!(cut(2, &history).await, Some(2));
    }

    #[tokio::test]
    async fn test_pending_approval_group_survives_when_it_precedes_the_raw_window() {
        let history = [
            batch(),
            approves("c1"),
            answers("c1", "one"),
            says("later one"),
            says("later two"),
        ];
        assert_eq!(cut(2, &history).await, None);
    }

    #[tokio::test]
    async fn test_repeated_pending_request_does_not_pin_trim_after_final_response() {
        let again = Message::new(Role::ASSISTANT, vec![asks("c2")]);
        let pending = [
            batch(),
            approves("c1"),
            again.clone(),
            answers("c1", "one"),
            says("later one"),
            says("later two"),
        ];
        assert_eq!(cut(2, &pending).await, None);
        let completed = [
            batch(),
            approves("c1"),
            again,
            approves("c2"),
            answers("c1", "one"),
            answers("c2", "two"),
            says("later one"),
            says("later two"),
        ];
        assert_eq!(cut(2, &completed).await, Some(6));
    }

    #[tokio::test]
    async fn test_multi_save_approval_batch_never_replays_orphaned_results() {
        let fake = Fake::new().await;
        let store = keeping(&fake, 2);
        save(&store, &[Message::user("old"), batch()]).await;
        save(&store, &[approves("c1"), answers("c1", "one")]).await;
        let end = [approves("c2"), answers("c2", "two"), says("done")];
        save(&store, &end).await;
        let kept = load(&store).await;
        assert_eq!(texts(&kept), ["done"]);
        assert_a_model_takes(&kept);
    }

    #[tokio::test]
    async fn test_trim_pairs_call_and_result_by_occurrence_when_an_id_is_reused() {
        let history = [calls("c1"), answers("c1", "one"), calls("c1")];
        assert_eq!(cut(2, &history).await, Some(2));
    }

    #[tokio::test]
    async fn test_trim_does_not_split_a_group_separated_by_a_plain_message() {
        let history = [
            calls("c1"),
            says("approval completed"),
            answers("c1", "ok"),
            says("done"),
        ];
        assert_eq!(cut(3, &history).await, Some(3));
    }

    #[tokio::test]
    async fn test_trim_follows_overlapping_linked_groups_to_a_stable_boundary() {
        let history = [
            calls("a"),
            says("between calls"),
            calls("c"),
            says("before a"),
            answers("a", "a"),
            says("before c"),
            answers("c", "c"),
            says("done"),
        ];
        assert_eq!(cut(7, &history).await, Some(7));
    }

    fn thinks_and_calls() -> [Message; 4] {
        let thought = ReasoningContent {
            id: Some("rs_1".to_owned()),
            text: Some("thinking".to_owned()),
            protected_data: Some("encrypted-reasoning".to_owned()),
            status: Some("completed".to_owned()),
        };
        let mut call = call_of("c1");
        call.additional_properties
            .insert("fc_id".to_owned(), "fc_1".into());
        [
            Message::new(Role::ASSISTANT, vec![thought.into()]),
            Message::new(Role::ASSISTANT, vec![call]),
            answers("c1", "ok"),
            says("done"),
        ]
    }

    #[tokio::test]
    async fn test_trim_discards_whole_reasoning_tool_group() {
        assert_eq!(cut(3, &thinks_and_calls()).await, Some(3));
    }

    #[tokio::test]
    async fn test_trimmed_reasoning_group_allows_later_stateless_replay() {
        assert_a_model_takes(&thinks_and_calls());
        let fake = Fake::new().await;
        let store = keeping(&fake, 3);
        save(&store, &thinks_and_calls()).await;
        assert_a_model_takes(&load(&store).await);
    }

    #[tokio::test]
    async fn test_trim_keeps_sources_that_have_no_output_of_their_own() {
        let mut history = ["c1", "c2", "c3", "c4", "c5"].map(calls).to_vec();
        history.push(answers("c5", "ok"));
        assert_eq!(cut(5, &history).await, Some(1));
    }

    #[tokio::test]
    async fn test_trim_does_not_empty_history_over_an_output_with_no_source() {
        let history = [
            Message::user("hi"),
            says("one"),
            says("two"),
            answers("gone", "ok"),
        ];
        assert_eq!(cut(3, &history).await, Some(1));
    }

    /// `WATCH` belongs to one connection. The read of the watched list must not need a second one.
    #[tokio::test]
    async fn test_save_reads_the_watched_history_through_the_pipeline_connection() {
        let fake = Fake::new().await;
        save(&keeping(&fake, 2), &[Message::user("hi")]).await;
        assert_eq!(fake.connections(), 1);
        let commands = fake.texts("");
        assert_eq!(commands[0], format!("WATCH {KEY}"));
        assert!(commands.contains(&format!("LRANGE {KEY} 0 -1")));
        let read = commands.iter().position(|one| one.starts_with("LRANGE"));
        let write = commands.iter().position(|one| one == "MULTI");
        assert!(read < write, "{commands:?}");
    }

    #[tokio::test]
    async fn test_save_raises_after_the_watch_retries_are_exhausted() {
        let fake = Fake::new().await;
        fake.plan(|command| {
            if command[0] == b"EXEC" {
                let other = serde_json::to_string(&Message::user("other")).unwrap();
                return Trouble::After(vec![words(&["RPUSH", KEY, &other])]);
            }
            Trouble::None
        });
        let store = keeping(&fake, 2);
        let error = store.save(&s1(), &[Message::user("hi")]).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);
        assert!(error.message().contains("not saved"), "{error}");
        assert_eq!(fake.commands("EXEC").len(), 8);
        assert!(fake.list(KEY).iter().all(|row| row.contains("other")));
    }
}
