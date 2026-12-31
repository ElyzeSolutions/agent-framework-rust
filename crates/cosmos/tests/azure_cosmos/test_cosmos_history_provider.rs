//! `azure-cosmos/tests/test_cosmos_history_provider.py`

use agent_framework_core::types::{ErrorKind, Message, Role};
use agent_framework_core::{HistoryStore, Session};
use agent_framework_cosmos::{CosmosHistory, CosmosHistoryBuilder, Credential, Environment};
use serde_json::{Value, json};

use crate::account::with_container;
use crate::support::{Fake, Seen};

pub const ENDPOINT: &str = "https://account.documents.azure.com:443/";
/// "key-123" in base64. The service gives only such keys.
pub const KEY: &str = "a2V5LTEyMw==";

fn mem(fake: &Fake) -> CosmosHistory {
    let builder = CosmosHistory::builder().source_id("mem");
    builder.in_container(fake.history_table()).build().unwrap()
}

/// Documents as the Python version writes them.
fn seed(fake: &Fake, messages: &[Message]) {
    for (index, message) in messages.iter().enumerate() {
        let document = json!({
            "id": format!("old-{index}"),
            "session_id": "s1",
            "sort_key": 1_024_000 * (index + 1),
            "source_id": "mem",
            "message": message,
        });
        fake.put("history", document);
    }
}

fn s1() -> Session {
    Session::with_id("s1")
}

/// The same for each query of one session: the values are parameters.
fn assert_asks_for(query: &Seen, session: &str) {
    assert_eq!(query.partition(), json!([session]));
    let parameters = json!([
        { "name": "@session_id", "value": session },
        { "name": "@source_id", "value": "mem" },
    ]);
    assert_eq!(query.body["parameters"], parameters);
}

fn owned(fake: &Fake) -> CosmosHistoryBuilder {
    CosmosHistory::builder()
        .endpoint(ENDPOINT)
        .transport(std::sync::Arc::new(fake.clone()))
        .credential(Credential::key(KEY).unwrap())
        .database("db1")
        .container("history")
        .environment(Environment::empty())
}

mod test_cosmos_history_provider_init {
    use std::sync::Arc;

    use agent_framework_core::{BoxFuture, History};
    use agent_framework_cosmos::TokenCredential;

    use super::*;

    #[test]
    fn test_uses_provided_container_client() {
        let store = mem(&Fake::new());
        assert_eq!(store.id(), "mem");
        assert_eq!((store.database_name(), store.container_name()), ("", ""));
        let history = History::new(store);
        assert!(history.load && history.save_input && history.save_answers);
    }

    #[test]
    fn test_uses_provided_cosmos_client() {
        let fake = Fake::new();
        let builder = CosmosHistory::builder()
            .source_id("mem")
            .client(fake.client());
        let store = builder
            .database("db1")
            .container("history")
            .build()
            .unwrap();
        assert_eq!(store.database_name(), "db1");
        assert_eq!(store.container_name(), "history");
        assert!(fake.seen().is_empty());
    }

    #[test]
    fn test_missing_required_settings_raises() {
        let builder = CosmosHistory::builder().environment(Environment::empty());
        let error = builder.build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
        assert!(error.message().contains("database_name"), "{error}");
    }

    struct Token;

    impl TokenCredential for Token {
        fn token<'a>(
            &'a self,
            scope: &'a str,
        ) -> BoxFuture<'a, Result<String, Box<dyn std::error::Error + Send + Sync>>> {
            assert_eq!(scope, "https://cosmos.azure.com/.default");
            Box::pin(async { Ok("token-1".into()) })
        }
    }

    #[tokio::test]
    async fn test_constructs_client_with_credential() {
        // "env-key" in base64.
        let environment = Environment::empty().with("AZURE_COSMOS_KEY", "ZW52LWtleQ==");
        let mut signatures = Vec::new();
        for credential in [
            None,
            Some(Credential::key(KEY).unwrap()),
            Some(Credential::key("ZW52LWtleQ==").unwrap()),
            Some(Credential::token(Token)),
        ] {
            let fake = Fake::new();
            fake.history_table();
            let mut builder = CosmosHistory::builder()
                .endpoint(ENDPOINT)
                .transport(Arc::new(fake.clone()))
                .database("db1")
                .container("history")
                .environment(environment.clone());
            if let Some(credential) = credential {
                builder = builder.credential(credential);
            }
            builder.build().unwrap().load(&s1()).await.unwrap();
            let seen = fake.seen().remove(0);
            assert_ne!(seen.header("x-ms-date"), "");
            signatures.push(seen.header("authorization").to_owned());
        }
        assert!(signatures[0].starts_with("type%3Dmaster%26ver%3D1.0%26sig%3D"));
        assert!(signatures[1].starts_with("type%3Dmaster%26ver%3D1.0%26sig%3D"));
        assert_ne!(signatures[0], signatures[1]);
        assert_eq!(signatures[3], "type%3Daad%26ver%3D1.0%26sig%3Dtoken-1");
    }
}

mod test_cosmos_history_provider_container_config {
    use super::*;

    #[tokio::test]
    async fn test_provider_container_name_is_used() {
        let fake = Fake::new();
        let builder = CosmosHistory::builder()
            .source_id("mem")
            .client(fake.client());
        let builder = builder.database("db1").container("custom-history");
        let store = builder.build().unwrap();

        store.load(&Session::with_id("session-123")).await.unwrap();

        let creations = fake.creations();
        assert_eq!(creations.len(), 1);
        assert_eq!(creations[0].body["id"], "custom-history");
        let paths = &creations[0].body["partitionKey"]["paths"];
        assert_eq!(*paths, json!(["/session_id"]));
    }
}

mod test_cosmos_history_provider_get_messages {
    use super::*;
    use crate::support::logs::logs_of;

    #[tokio::test]
    async fn test_returns_deserialized_messages() {
        let fake = Fake::new();
        let store = mem(&fake);
        seed(&fake, &[Message::user("Hello"), Message::assistant("Hi")]);

        let messages = store.load(&s1()).await.unwrap();

        assert_eq!(messages, [Message::user("Hello"), Message::assistant("Hi")]);
        let query = &fake.queries()[0];
        assert_asks_for(query, "s1");
        assert_eq!(
            query.query(),
            "SELECT c.message, c.exact_numbers FROM c \
             WHERE c.session_id = @session_id AND c.source_id = @source_id \
             ORDER BY c.sort_key ASC"
        );
    }

    #[tokio::test]
    async fn test_empty_returns_empty() {
        let store = mem(&Fake::new());
        assert_eq!(store.load(&s1()).await.unwrap(), []);
    }

    /// In Rust the session makes the new id, so the store never gets an empty one.
    #[tokio::test]
    async fn test_none_session_id_generates_guid_partition_key() {
        let fake = Fake::new();
        let store = mem(&fake);
        let session = Session::with_id("");

        store.load(&session).await.unwrap();

        let query = &fake.queries()[0];
        let key = query.partition()[0].as_str().unwrap().to_owned();
        assert!(!key.is_empty() && key != "default");
        assert_eq!(key.len(), 36);
        assert_asks_for(query, &key);
        assert_ne!(Session::with_id("").id(), key);
    }

    #[test]
    fn test_skips_non_dict_message_payload() {
        let fake = Fake::new();
        let store = mem(&fake);
        for (id, message) in [("1", json!("bad")), ("2", Value::Null)] {
            let document = json!({
                "id": id, "session_id": "s1", "sort_key": 1024, "source_id": "mem", "message": message,
            });
            fake.put("history", document);
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        let (messages, logs) = logs_of(|| runtime.block_on(store.load(&s1())).unwrap());

        assert_eq!(messages, []);
        assert_eq!(logs.len(), 2);
        assert!(logs[0].contains("non-mapping message payload"), "{logs:?}");
    }
}

mod test_cosmos_history_provider_list_sessions {
    use super::*;

    #[tokio::test]
    async fn test_list_sessions_returns_unique_sorted_ids() {
        let fake = Fake::new();
        let store = mem(&fake);
        fake.set_parts(3);
        for (index, session) in ["s2", "s1", "s1", "s3"].iter().enumerate() {
            let document =
                json!({ "id": index.to_string(), "session_id": session, "source_id": "mem" });
            fake.put("history", document);
        }
        fake.put(
            "history",
            json!({ "id": "9", "session_id": "s4", "source_id": "other" }),
        );

        assert_eq!(store.sessions().await.unwrap(), ["s1", "s2", "s3"]);

        let queries = fake.queries();
        assert_eq!(queries.len(), 3);
        for query in queries {
            let text = "SELECT DISTINCT VALUE c.session_id FROM c WHERE c.source_id = @source_id";
            assert_eq!(query.query(), text);
            assert_eq!(
                query.body["parameters"],
                json!([{ "name": "@source_id", "value": "mem" }])
            );
        }
    }
}

mod test_cosmos_history_provider_save_messages {
    use super::*;

    #[tokio::test]
    async fn test_saves_messages() {
        let fake = Fake::new();
        let store = mem(&fake);
        let messages = [Message::user("Hello"), Message::assistant("Hi")];

        store.save(&s1(), &messages).await.unwrap();

        let batches = fake.batches();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].partition(), json!(["s1"]));
        let documents = batches[0].operations("Create");
        assert_eq!(documents.len(), 2);
        assert_eq!(documents[0]["session_id"], "s1");
        assert_eq!(documents[0]["message"]["role"], "user");
    }

    #[tokio::test]
    async fn test_empty_messages_noop() {
        let fake = Fake::new();
        mem(&fake).save(&s1(), &[]).await.unwrap();
        assert!(fake.seen().is_empty());
    }

    #[tokio::test]
    async fn test_filters_replayed_transcript_prefix() {
        let fake = Fake::new();
        let store = mem(&fake);
        seed(&fake, &[Message::user("A"), Message::assistant("B")]);
        let incoming = [
            Message::user("A"),
            Message::assistant("B"),
            Message::user("C"),
        ];

        store.save(&s1(), &incoming).await.unwrap();

        let documents = fake.batches()[0].operations("Create");
        assert_eq!(documents.len(), 1);
        assert_eq!(documents[0]["message"]["contents"][0]["text"], "C");
        assert_eq!(fake.queries().len(), 1);
        assert_eq!(store.load(&s1()).await.unwrap(), incoming);
    }

    #[tokio::test]
    async fn test_skips_exact_replayed_transcript() {
        let fake = Fake::new();
        let store = mem(&fake);
        let messages = [Message::user("A"), Message::assistant("B")];
        seed(&fake, &messages);

        store.save(&s1(), &messages).await.unwrap();

        assert_eq!(fake.queries().len(), 1);
        assert!(fake.batches().is_empty());
    }

    #[tokio::test]
    async fn test_batches_when_message_count_exceeds_limit() {
        let fake = Fake::new();
        let store = mem(&fake);
        let messages: Vec<_> = (0..101)
            .map(|index| Message::user(format!("msg-{index}")))
            .collect();

        store.save(&s1(), &messages).await.unwrap();

        let batches = fake.batches();
        let sizes: Vec<_> = batches
            .iter()
            .map(|batch| batch.operations("Create").len())
            .collect();
        assert_eq!(sizes, [100, 1]);
        assert!(
            batches
                .iter()
                .all(|batch| batch.partition() == json!(["s1"]))
        );
        assert_eq!(store.load(&s1()).await.unwrap(), messages);
    }
}

mod test_cosmos_history_provider_clear {
    use super::*;

    #[tokio::test]
    async fn test_clear_deletes_all_session_items() {
        let fake = Fake::new();
        let store = mem(&fake);
        for id in ["1", "2"] {
            fake.put(
                "history",
                json!({ "id": id, "session_id": "s1", "source_id": "mem" }),
            );
        }

        store.clear(&s1()).await.unwrap();

        let batches = fake.batches();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].operations("Delete"), ["1", "2"]);
        assert_eq!(batches[0].partition(), json!(["s1"]));
        let query = &fake.queries()[0];
        assert_asks_for(query, "s1");
        assert_eq!(
            query.query(),
            "SELECT c.id FROM c WHERE c.session_id = @session_id AND c.source_id = @source_id"
        );
    }
}

/// In Rust the agent calls the store. These tests do what the agent does.
mod test_cosmos_history_provider_before_after_run {
    use agent_framework_core::{ContextProvider, History};

    use super::*;

    #[tokio::test]
    async fn test_before_run_loads_history() {
        let fake = Fake::new();
        let history = History::new(mem(&fake));
        seed(&fake, &[Message::user("old msg")]);
        assert_eq!(history.id(), "mem");

        let store = &history.as_history().unwrap().store;
        let messages = store.load(&s1()).await.unwrap();

        assert_eq!(messages[0].text(), "old msg");
    }

    #[tokio::test]
    async fn test_after_run_stores_input_and_response() {
        let fake = Fake::new();
        let history = History::new(mem(&fake));
        let run = [Message::user("hi"), Message::assistant("hello")];

        history.store.save(&s1(), &run).await.unwrap();

        let batches = fake.batches();
        assert_eq!(batches.len(), 1);
        let documents = batches[0].operations("Create");
        let said = |index: usize| {
            let message = &documents[index]["message"];
            (
                message["role"].clone(),
                message["contents"][0]["text"].clone(),
            )
        };
        assert_eq!(documents.len(), 2);
        assert_eq!(said(0), (json!("user"), json!("hi")));
        assert_eq!(said(1), (json!("assistant"), json!("hello")));
        assert_eq!(run[1].role, Role::ASSISTANT);
    }
}

mod test_cosmos_history_provider_close {
    use super::*;

    #[tokio::test]
    async fn test_close_closes_owned_client() {
        let fake = Fake::new();
        let store = owned(&fake).build().unwrap();
        store.load(&s1()).await.unwrap();
        let requests = fake.seen().len();

        store.close().await;

        store.load(&s1()).await.unwrap_err();
        assert_eq!(fake.seen().len(), requests);
    }

    #[tokio::test]
    async fn test_close_does_not_close_external_client() {
        let fake = Fake::new();
        let client = fake.client();
        let builder = CosmosHistory::builder()
            .source_id("mem")
            .client(std::sync::Arc::clone(&client));
        let store = builder
            .database("db1")
            .container("history")
            .build()
            .unwrap();

        store.close().await;

        client.create_database("still-open").await.unwrap();
    }

    /// Rust has no block that closes at its end. Closing twice is harmless, so a program can close wherever a scope ends.
    #[tokio::test]
    async fn test_async_context_manager_closes_owned_client() {
        let fake = Fake::new();
        let store = owned(&fake).build().unwrap();
        store.close().await;
        store.close().await;
        store
            .save(&s1(), &[Message::user("late")])
            .await
            .unwrap_err();
        assert!(fake.seen().is_empty());
    }
}

/// Run it with `--ignored` and the four variables `AZURE_COSMOS_*` of an account or an emulator. The database must exist.
/// The name of the container is only the start of the name of a new one.
#[tokio::test]
#[ignore = "needs an Azure Cosmos DB account or its emulator"]
async fn test_cosmos_history_provider_roundtrip_with_emulator() {
    with_container(roundtrip).await;
}

async fn roundtrip(container: String) {
    let store = CosmosHistory::builder()
        .source_id("cosmos_integration")
        .container(container)
        .build()
        .unwrap();
    let session = Session::new();
    let messages = [
        Message::user("Hello Cosmos"),
        Message::assistant("Hi from Cosmos"),
    ];

    store.save(&session, &messages).await.unwrap();
    assert_eq!(store.load(&session).await.unwrap(), messages);
    store.save(&session, &messages).await.unwrap();
    assert_eq!(store.count(&session).await.unwrap(), 2);
    let sessions = store.sessions().await.unwrap();
    assert!(sessions.iter().any(|id| id == session.id()));
    assert_eq!(store.clear(&session).await.unwrap(), 2);
    assert_eq!(store.load(&session).await.unwrap(), []);
}
