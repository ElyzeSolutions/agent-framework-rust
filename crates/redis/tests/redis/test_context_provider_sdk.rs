//! `test_context_provider_sdk.py`: what the server gets for a message.

use agent_framework_types::Message;

use crate::records::Embedder;
use crate::support::Fake;
use crate::support::data::Entry;
use crate::support::memory::{finish, memory};

const USER: &str = "741d939b20a14a679b21b74e0ee0e15e77e6d3ab441a27e343ef299d7b0d5b5f";

#[tokio::test]
async fn test_after_run_encodes_messages_with_optional_fields_omitted() {
    for has_all_names in [false, true] {
        let fake = Fake::new().await;
        let mut provider = memory(&fake);
        if has_all_names {
            provider = provider.application_id("app-1").agent_id("agent-1");
        }
        let provider = provider.build().unwrap();
        let input = vec![Message::user("Remember tea")];
        finish(&provider, input, vec![]).await.unwrap();
        assert_eq!(fake.commands("FT.CREATE").len(), 1);
        assert_eq!(fake.commands("HSET").len(), 1);
        let hash = fake.hash(&fake.keys()[0]);
        for (name, value) in [
            ("content", "Remember tea"),
            ("user_id", "user-1"),
            ("af_scope_v1_user_id", USER),
            ("conversation_id", "session-1"),
            ("thread_id", "session-1"),
            (
                "af_scope_v1_conversation_id",
                "a0f9ed214cbba3bda4b171d1a5c3116093ec5f4850d7dca1d19543555b2f5b3d",
            ),
            (
                "af_scope_v1_thread_id",
                "e8311748a4d03f343057399fdf469f4b8233d64d265e56c46dfe1278944686bf",
            ),
        ] {
            assert_eq!(hash[name], value);
        }
        assert!(!hash.contains_key("message_id"));
        assert!(!hash.contains_key("author_name"));
        for (name, value) in [("application_id", "app-1"), ("agent_id", "agent-1")] {
            let value = has_all_names.then_some(value);
            assert_eq!(hash.get(name).map(String::as_str), value);
            assert_eq!(
                hash.contains_key(&format!("af_scope_v1_{name}")),
                has_all_names
            );
        }
    }
}

/// A value that is missing has no entry, and an empty one stays.
#[tokio::test]
async fn test_borrowed_index_omits_null_values_without_changing_nonnull_values_or_input() {
    let fake = Fake::new().await;
    let provider = memory(&fake).application_id("configured-app");
    let provider = provider.agent_id("configured-agent").build().unwrap();
    let mut message = Message::user("Remember tea").with_id("0");
    message.author_name = Some(String::new());
    finish(&provider, vec![message], vec![]).await.unwrap();
    let hash = fake.hash(&fake.keys()[0]);
    assert_eq!(hash["application_id"], "configured-app");
    assert_eq!(hash["agent_id"], "configured-agent");
    assert_eq!(hash["message_id"], "0");
    assert_eq!(hash["author_name"], "");
    // A session in Rust always has an id, so these two are always there.
    assert_eq!(hash["thread_id"], "session-1");
    assert_eq!(hash["conversation_id"], "session-1");
    let names = ["mime_type", "embedding"];
    assert!(
        names.iter().all(|name| !hash.contains_key(*name)),
        "{hash:?}"
    );
    assert_eq!(fake.commands("HSET").len(), 1);
}

#[tokio::test]
async fn test_borrowed_index_omits_unfilled_vector_placeholder() {
    let fake = Fake::new().await;
    let provider = memory(&fake).build().unwrap();
    let input = vec![Message::user("Remember tea")];
    finish(&provider, input, vec![]).await.unwrap();
    let hash = fake.hash(&fake.keys()[0]);
    let names: Vec<_> = hash.keys().map(String::as_str).collect();
    let expected = [
        "af_scope_v1_conversation_id",
        "af_scope_v1_thread_id",
        "af_scope_v1_user_id",
        "content",
        "conversation_id",
        "role",
        "thread_id",
        "user_id",
    ];
    assert_eq!(names, expected);
}

#[tokio::test]
async fn test_borrowed_index_retains_generated_vector_buffer() {
    let fake = Fake::new().await;
    let embedder = Embedder::new([1.0, 0.0]);
    let provider = memory(&fake).embedder("embedding", 2, embedder.clone());
    let provider = provider.build().unwrap();
    let input = vec![Message::user("Remember tea")];
    finish(&provider, input, vec![]).await.unwrap();
    assert_eq!(embedder.calls().len(), 1);
    let Some(Entry::Hash(hash)) = fake.entry(&fake.keys()[0]) else {
        panic!("no hash");
    };
    assert_eq!(hash["embedding"], [0, 0, 128, 63, 0, 0, 0, 0]);
}
