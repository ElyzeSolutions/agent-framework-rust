//! What a history writes and reads.

use agent_framework_redis::RedisHistory;
use agent_framework_types::{Message, Role};
use serde_json::Value;

use crate::support::Fake;
use crate::support::talk::{KEY, history, keeping, load, s1, save, seed, texts};

/// The messages that were sent to the list, each transaction as one list.
fn pushed(fake: &Fake) -> Vec<Vec<Value>> {
    let commands = fake.commands("RPUSH");
    let rows = commands.iter().map(|command| {
        assert_eq!(command[1], KEY.as_bytes());
        let rows = command[2..].iter();
        rows.map(|row| serde_json::from_slice(row).unwrap())
            .collect()
    });
    rows.collect()
}

fn pushed_texts(fake: &Fake) -> Vec<String> {
    let rows = pushed(fake).into_iter().flatten();
    let texts = rows.map(|row| row["contents"][0]["text"].as_str().unwrap().to_owned());
    texts.collect()
}

mod test_redis_history_provider_get_messages {
    use super::*;

    #[tokio::test]
    async fn test_returns_deserialized_messages() {
        let fake = Fake::new().await;
        // As the Python version writes them.
        for (role, text) in [("user", "Hello"), ("assistant", "Hi!")] {
            let row = format!(
                r#"{{"type": "message", "role": "{role}", "contents": [{{"type": "text", "text": "{text}"}}], "additional_properties": {{}}}}"#
            );
            fake.run(&["RPUSH", KEY, &row]);
        }
        let messages = load(&history(&fake)).await;
        assert_eq!(texts(&messages), ["Hello", "Hi!"]);
        assert_eq!(messages[0].role, Role::USER);
        assert_eq!(messages[1].role, Role::ASSISTANT);
    }

    #[tokio::test]
    async fn test_empty_returns_empty() {
        let fake = Fake::new().await;
        assert_eq!(load(&history(&fake)).await, []);
    }
}

mod test_redis_history_provider_save_messages {
    use super::*;

    #[tokio::test]
    async fn test_saves_serialized_messages() {
        let fake = Fake::new().await;
        let messages = [Message::user("Hello"), Message::assistant("Hi")];
        save(&history(&fake), &messages).await;
        assert_eq!(pushed_texts(&fake), ["Hello", "Hi"]);
        assert_eq!(fake.commands("EXEC").len(), 1);
    }

    #[tokio::test]
    async fn test_empty_messages_noop() {
        let fake = Fake::new().await;
        save(&history(&fake), &[]).await;
        assert_eq!(fake.connections(), 0);
    }

    #[tokio::test]
    async fn test_max_messages_trimming() {
        let fake = Fake::new().await;
        let messages = ["a", "b", "c"].map(Message::user);
        save(&keeping(&fake, 2), &messages).await;
        assert_eq!(fake.texts("LTRIM"), [format!("LTRIM {KEY} 1 -1")]);
        assert_eq!(fake.list(KEY).len(), 2);
        assert!(messages.iter().all(|message| message.message_id.is_none()));
    }

    #[tokio::test]
    async fn test_no_trim_when_under_limit() {
        let fake = Fake::new().await;
        seed(&fake, &["a", "b", "c"].map(Message::user));
        save(&keeping(&fake, 10), &[Message::user("msg")]).await;
        assert_eq!(fake.texts("LTRIM"), Vec::<String>::new());
        assert_eq!(fake.list(KEY).len(), 4);
    }

    #[tokio::test]
    async fn test_max_messages_zero_retains_nothing() {
        let fake = Fake::new().await;
        save(&keeping(&fake, 0), &[Message::user("msg")]).await;
        // The server sees nothing, so its log and its copies do not have the message.
        assert_eq!(fake.connections(), 0);
    }

    #[tokio::test]
    async fn test_max_messages_zero_leaves_stored_history_alone() {
        let fake = Fake::new().await;
        seed(&fake, &[Message::user("old")]);
        save(&keeping(&fake, 0), &[Message::user("msg")]).await;
        assert_eq!(fake.list(KEY).len(), 1);
    }
}

mod test_redis_history_provider_clear {
    use super::*;

    #[tokio::test]
    async fn test_clear_calls_delete() {
        let fake = Fake::new().await;
        seed(&fake, &[Message::user("old")]);
        history(&fake).clear(&s1()).await.unwrap();
        assert_eq!(fake.texts("DEL"), [format!("DEL {KEY}")]);
        assert_eq!(fake.keys(), Vec::<String>::new());
    }
}

/// In Rust the agent decides what it loads and saves, so an agent runs here.
mod test_redis_history_provider_before_after_run {
    use agent_framework_agent::ChatAgent;
    use agent_framework_core::{AgentExt as _, History};
    use agent_framework_testkit::{FakeClient, say};

    use super::*;

    async fn run(store: RedisHistory, change: impl FnOnce(&mut History)) -> FakeClient {
        let client = FakeClient::new([say("hello")]);
        let mut history = History::new(store);
        change(&mut history);
        let agent = ChatAgent::builder(client.clone()).provider(history);
        let agent = agent.build().unwrap();
        agent.run("hi").session(&s1()).await.unwrap();
        client
    }

    #[tokio::test]
    async fn test_before_run_loads_history() {
        let fake = Fake::new().await;
        seed(&fake, &[Message::user("old msg")]);
        let client = run(history(&fake), |_| {}).await;
        let request = client.requests().remove(0);
        let sent = request.messages.visible().map(Message::text);
        assert_eq!(sent.collect::<Vec<_>>(), ["old msg", "hi"]);
    }

    #[tokio::test]
    async fn test_after_run_stores_input_and_response() {
        let fake = Fake::new().await;
        run(history(&fake), |_| {}).await;
        assert_eq!(pushed_texts(&fake), ["hi", "hello"]);
        assert_eq!(fake.commands("EXEC").len(), 1);
    }

    #[tokio::test]
    async fn test_after_run_skips_when_no_messages() {
        let fake = Fake::new().await;
        run(history(&fake), |history| {
            history.load = false;
            history.save_input = false;
            history.save_answers = false;
        })
        .await;
        assert_eq!(fake.texts("MULTI"), Vec::<String>::new());
        assert_eq!(fake.keys(), Vec::<String>::new());
    }
}

mod test_redis_history_provider_deduplication {
    use super::*;

    #[tokio::test]
    async fn test_deduplicates_identical_messages() {
        let fake = Fake::new().await;
        let messages = [Message::user("hello"), Message::assistant("hi there")];
        seed(&fake, &messages);
        save(&history(&fake), &messages).await;
        assert_eq!(pushed(&fake).len(), 0);
        assert_eq!(fake.texts("EXEC"), Vec::<String>::new());
    }

    #[tokio::test]
    async fn test_only_appends_new_messages() {
        let fake = Fake::new().await;
        let messages = [
            Message::user("hello"),
            Message::assistant("hi there"),
            Message::user("how are you?"),
        ];
        seed(&fake, &messages[..2]);
        save(&history(&fake), &messages).await;
        assert_eq!(pushed_texts(&fake), ["how are you?"]);
    }

    #[tokio::test]
    async fn test_different_roles_same_text_not_deduplicated() {
        let fake = Fake::new().await;
        let first = Message::user("ping").with_id("original-ping");
        seed(&fake, std::slice::from_ref(&first));
        save(&history(&fake), &[first, Message::assistant("ping")]).await;
        let pushed = pushed(&fake);
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0].len(), 1);
        assert_eq!(pushed[0][0]["role"], "assistant");
    }

    #[tokio::test]
    async fn test_repeated_user_turn_is_not_deduplicated() {
        let fake = Fake::new().await;
        let turn = |answer| [Message::user("yes"), Message::assistant(answer)];
        seed(&fake, &turn("first reply"));
        save(&history(&fake), &turn("second reply")).await;
        assert_eq!(pushed_texts(&fake), ["yes", "second reply"]);
    }

    /// The caller has the whole conversation, and the store has only its end.
    #[tokio::test]
    async fn test_trimmed_messages_not_reappended() {
        let fake = Fake::new().await;
        let messages = [Message::user("old"), Message::assistant("new")];
        seed(&fake, &messages[1..]);
        save(&history(&fake), &messages).await;
        assert_eq!(pushed(&fake).len(), 0);
    }

    #[tokio::test]
    async fn test_preserves_duplicate_content() {
        let fake = Fake::new().await;
        save(&history(&fake), &["yes", "yes"].map(Message::user)).await;
        assert_eq!(pushed_texts(&fake), ["yes", "yes"]);
    }
}
