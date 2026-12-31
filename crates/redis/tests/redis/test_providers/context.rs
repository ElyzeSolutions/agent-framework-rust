//! The memory.

use agent_framework_core::ContextProvider;
use agent_framework_redis::RedisContext;
use agent_framework_types::{ErrorKind, Message};

use crate::records::Embedder;
use crate::support::Fake;
use crate::support::memory::{ask, finish, finish_in, memory, remember};

/// The part of the command for the index after this word.
async fn schema(provider: &RedisContext, fake: &Fake) -> String {
    ask(provider, "hello").await.unwrap();
    fake.texts("FT.CREATE").pop().unwrap()
}

mod test_redis_context_provider_init {
    use super::*;

    #[tokio::test]
    async fn test_basic_construction() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        assert_eq!(provider.id(), "ctx");
        assert_eq!(provider.index_name(), "context");
        assert_eq!(fake.connections(), 0);
        let create = schema(&provider, &fake).await;
        assert!(create.starts_with("FT.CREATE context ON HASH PREFIX 1 context SCHEMA "));
        assert!(fake.texts("FT.SEARCH")[0].contains("@af_scope_v1_user_id:{"));
    }

    #[tokio::test]
    async fn test_custom_params() {
        let fake = Fake::new().await;
        let provider = memory(&fake)
            .index_name("my_idx")
            .key_prefix("my_prefix")
            .application_id("app1")
            .agent_id("agent1")
            .prompt("Custom prompt")
            .build()
            .unwrap();
        let create = schema(&provider, &fake).await;
        assert!(create.starts_with("FT.CREATE my_idx ON HASH PREFIX 1 my_prefix SCHEMA "));
        remember(&provider, &["tea"]).await;
        let hash = fake.hash(&fake.keys()[0]);
        assert_eq!(hash["application_id"], "app1");
        assert_eq!(hash["agent_id"], "agent1");
        assert!(fake.keys()[0].starts_with("my_prefix:"));
        let added = ask(&provider, "tea?").await.unwrap();
        assert_eq!(added[0].text(), "Custom prompt\ntea");
    }

    #[tokio::test]
    async fn test_default_context_prompt() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        remember(&provider, &["tea"]).await;
        let added = ask(&provider, "tea?").await.unwrap();
        assert!(added[0].text().contains("Memories"), "{added:?}");
    }
}

mod test_redis_context_provider_validate_filters {
    use super::*;

    #[tokio::test]
    async fn test_no_filters_raises() {
        let fake = Fake::new().await;
        let error = RedisContext::builder(fake.connection())
            .build()
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("At least one"), "{error}");
    }

    #[tokio::test]
    async fn test_any_single_filter_ok() {
        let fake = Fake::new().await;
        let builder = || RedisContext::builder(fake.connection());
        for builder in [
            builder().user_id("u"),
            builder().agent_id("a"),
            builder().application_id("app"),
        ] {
            builder.build().unwrap();
        }
    }
}

mod test_redis_context_provider_schema {
    use super::*;

    #[tokio::test]
    async fn test_schema_has_expected_fields() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        let create = schema(&provider, &fake).await;
        for name in ["role", "content", "message_id"] {
            assert!(create.contains(&format!(" {name} ")), "{create}");
        }
        for name in [
            "application_id",
            "agent_id",
            "user_id",
            "thread_id",
            "conversation_id",
        ] {
            assert!(!create.contains(&format!(" {name} ")), "{create}");
            assert!(create.contains(&format!(" af_scope_v1_{name} ")));
        }
    }

    #[tokio::test]
    async fn test_schema_no_vector_without_vectorizer() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        let create = schema(&provider, &fake).await;
        assert!(!create.contains("VECTOR"), "{create}");
    }
}

mod test_redis_context_provider_before_run {
    use super::*;

    #[tokio::test]
    async fn test_search_results_added_to_context() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        remember(&provider, &["test Memory A", "query Memory B"]).await;
        let added = ask(&provider, "test query").await.unwrap();
        assert_eq!(added.len(), 1);
        let text = added[0].text();
        assert!(text.contains("Memory A") && text.contains("Memory B"));
    }

    #[tokio::test]
    async fn test_empty_input_no_search() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        assert_eq!(ask(&provider, "   ").await.unwrap(), []);
        assert_eq!(fake.connections(), 0);
    }

    /// The memories of another session of the same person are there too.
    #[tokio::test]
    async fn test_before_run_searches_without_session_id() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        let input = vec![Message::user("Memory")];
        finish_in(&provider, "another", input, vec![])
            .await
            .unwrap();
        assert_eq!(ask(&provider, "memory").await.unwrap().len(), 1);
        let search = fake.texts("FT.SEARCH").pop().unwrap();
        assert!(!search.contains("thread_id") && !search.contains("conversation_id"));
    }

    #[tokio::test]
    async fn test_empty_results_no_messages() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        assert_eq!(ask(&provider, "hello").await.unwrap(), []);
        assert_eq!(fake.commands("FT.SEARCH").len(), 1);
    }
}

mod test_redis_context_provider_after_run {
    use super::*;

    #[tokio::test]
    async fn test_stores_messages() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        let input = vec![Message::user("user input")];
        let answer = vec![Message::assistant("response text")];
        finish(&provider, input, answer).await.unwrap();
        let mut roles: Vec<_> = fake
            .keys()
            .iter()
            .map(|key| fake.hash(key)["role"].clone())
            .collect();
        roles.sort_unstable();
        assert_eq!(roles, ["assistant", "user"]);
        assert_eq!(fake.commands("EXEC").len(), 1);
    }

    #[tokio::test]
    async fn test_skips_empty_conversations() {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        remember(&provider, &["   "]).await;
        assert_eq!(fake.connections(), 0);
    }

    #[tokio::test]
    async fn test_stores_partition_fields() {
        let fake = Fake::new().await;
        let provider = memory(&fake).application_id("app").agent_id("ag");
        let provider = provider.user_id("u1").build().unwrap();
        let input = vec![Message::user("hello")];
        finish_in(&provider, "s1", input, vec![]).await.unwrap();
        let hash = fake.hash(&fake.keys()[0]);
        for (name, value) in [
            ("application_id", "app"),
            ("agent_id", "ag"),
            ("user_id", "u1"),
            ("conversation_id", "s1"),
        ] {
            assert_eq!(hash[name], value);
        }
    }
}

mod test_redis_context_provider_hybrid_query {
    use super::*;

    #[tokio::test]
    async fn test_aggregate_hybrid_query_uses_alpha() {
        let fake = Fake::new().await;
        let embedder = Embedder::new(vec![0.1; 128]);
        let provider = memory(&fake)
            .embedder("embedding", 128, embedder)
            .vector_weight(0.5)
            .build()
            .unwrap();
        remember(&provider, &["test result"]).await;
        let added = ask(&provider, "test query").await.unwrap();
        assert!(added[0].text().contains("test result"));
        let search = fake.texts("FT.AGGREGATE").pop().unwrap();
        let formula = "0.5*@__score + 0.5*@vector_similarity";
        assert!(search.contains(formula), "{search}");
    }
}
