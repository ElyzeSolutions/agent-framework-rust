//! `test_context_provider_edges.py`: the index, the names and the words of the memory.

use agent_framework_core::embedding::{Element, EmbeddingOptions};
use agent_framework_redis::{Distance, RedisContext, RedisContextBuilder};
use agent_framework_types::{Content, ErrorKind, Message};
use half::{bf16, f16};

use crate::records::{Embedder, last, params};
use crate::support::Fake;
use crate::support::data::Entry;
use crate::support::memory::{ask, finish, memory, remember};
use crate::support::server::{Trouble, words};

/// The digest of the name `user-1` of a user. The other values here are also from the Python version.
const USER: &str = "741d939b20a14a679b21b74e0ee0e15e77e6d3ab441a27e343ef299d7b0d5b5f";

async fn built(
    change: impl FnOnce(RedisContextBuilder) -> RedisContextBuilder,
) -> (Fake, RedisContext) {
    let fake = Fake::new().await;
    let provider = change(memory(&fake)).build().unwrap();
    (fake, provider)
}

#[tokio::test]
async fn test_build_filter_from_dict_combines_multiple_tags() {
    let (fake, provider) = built(|memory| memory.application_id("App,1").user_id("user|1")).await;
    ask(&provider, "hello").await.unwrap();
    let search = fake.texts("FT.SEARCH").remove(0);
    let filter = "(@af_scope_v1_application_id:{b98d86e4793fe2652dffb172be5adec12a614dc8f52df808c708a5e235c14f71} @af_scope_v1_user_id:{f4f75475c2093b07249a8571a174480ffff6ee9d9478a54317230042b74508bd})";
    assert!(search.contains(filter), "{search}");
    assert!(!search.contains("App,1") && !search.contains("user|1"));
}

#[tokio::test]
async fn test_scope_tokens_preserve_identity_and_field_domain() {
    let fake = Fake::new().await;
    let mut tokens = Vec::new();
    for builder in [
        memory(&fake).user_id("Alice"),
        memory(&fake).user_id("alice"),
        memory(&fake).user_id("same").agent_id("same"),
        memory(&fake).user_id("a,b|c\\ d{}*"),
    ] {
        remember(&builder.build().unwrap(), &["hello"]).await;
        let set = fake.commands("HSET").pop().unwrap();
        let hash = fake.hash(std::str::from_utf8(&set[1]).unwrap());
        for name in ["af_scope_v1_user_id", "af_scope_v1_agent_id"] {
            tokens.extend(hash.get(name).cloned());
        }
    }
    let expected = [
        "81df98ba693dcd7544b6f759e15b1d8e12213fe1bd78eb1bf568b917cf9d677d",
        "d40652fb3c67deaa009ca7958404aafb44a2a0083efad5e107ef4e3f04ebb4db",
        "ec69867373d0f1d8de4aa10e388468dbb2013e66248739b4e537edbc305cea88",
        "7e89f7380271267caf4d0070be50bfa9de8b746533853353868127176f8e6625",
    ];
    assert_eq!(tokens[..4], expected);
    let is_plain = |letter: char| matches!(letter, '0'..='9' | 'a'..='f');
    assert!(tokens[4].chars().all(is_plain), "{}", tokens[4]);
}

#[tokio::test]
async fn test_schema_dict_includes_vector_configuration() {
    let (fake, provider) = built(|memory| {
        let memory = memory.embedder("embedding", 3, Embedder::new([1.0, 0.0, 0.0]));
        let memory = memory.element(Element::Float16);
        memory.distance(Distance::Euclidean).flat()
    })
    .await;
    ask(&provider, "hello").await.unwrap();
    let create = fake.texts("FT.CREATE").remove(0);
    let field = " embedding VECTOR FLAT 6 TYPE FLOAT16 DIM 3 DISTANCE_METRIC L2";
    assert!(create.contains(field), "{create}");
}

#[tokio::test]
async fn test_schema_uses_versioned_identity_preserving_scope_tags() {
    let (fake, provider) = built(|memory| memory).await;
    ask(&provider, "hello").await.unwrap();
    let create = fake.texts("FT.CREATE").remove(0);
    for name in [
        "application_id",
        "agent_id",
        "user_id",
        "thread_id",
        "conversation_id",
    ] {
        assert!(!create.contains(&format!(" {name} ")), "{create}");
        let field = format!(" af_scope_v1_{name} TAG SEPARATOR \u{1f} CASESENSITIVE");
        assert!(create.contains(&field), "{create}");
    }
}

#[tokio::test]
async fn test_ensure_index_short_circuits_after_first_initialization() {
    let (fake, provider) = built(|memory| memory).await;
    ask(&provider, "hello").await.unwrap();
    fake.forget_commands();
    ask(&provider, "hello").await.unwrap();
    assert_eq!(fake.texts("FT.INFO"), Vec::<String>::new());
    assert_eq!(fake.texts("FT.CREATE"), Vec::<String>::new());
    assert_eq!(fake.commands("FT.SEARCH").len(), 1);
}

/// An index that fits is used as it is. Rust does not send the command for a new one then.
#[tokio::test]
async fn test_ensure_index_validates_existing_schema_before_create() {
    let (fake, provider) = built(|memory| memory).await;
    remember(&provider, &["hello"]).await;
    fake.forget_commands();
    let second = memory(&fake).build().unwrap();
    assert_eq!(ask(&second, "hello").await.unwrap().len(), 1);
    let commands = fake.texts("");
    assert_eq!(commands.len(), 2, "{commands:?}");
    assert_eq!(commands[0], "FT.INFO context");
}

#[tokio::test]
async fn test_existing_index_schema_checks_reuse_active_client() {
    let (fake, provider) = built(|memory| memory).await;
    ask(&provider, "hello").await.unwrap();
    let connection = fake.connection();
    let before = fake.connections();
    for _ in 0..2 {
        let provider = RedisContext::builder(connection.clone()).user_id("user-1");
        ask(&provider.build().unwrap(), "hello").await.unwrap();
    }
    assert_eq!(fake.commands("FT.INFO").len(), 4);
    assert_eq!(fake.connections(), before + 1);
}

/// The memories stay, and the new index finds them.
#[tokio::test]
async fn test_ensure_index_validates_before_overwriting_compatible_index() {
    let (fake, provider) = built(|memory| memory).await;
    remember(&provider, &["hello"]).await;
    fake.forget_commands();
    let provider = memory(&fake).overwrite_index().build().unwrap();
    assert_eq!(ask(&provider, "hello").await.unwrap().len(), 1);
    let commands = fake.texts("");
    let create = commands[2].starts_with("FT.CREATE context ");
    assert!(create, "{commands:?}");
    assert_eq!(
        [&commands[0], &commands[1], &commands[3]],
        ["FT.INFO context", "FT.DROPINDEX context", "FT.INFO context"]
    );
}

/// The command for an index with the same name and another prefix.
fn other_index() -> Vec<Vec<u8>> {
    let command = "FT.CREATE context ON HASH PREFIX 1 other SCHEMA content TEXT";
    words(&command.split(' ').collect::<Vec<_>>())
}

#[tokio::test]
async fn test_ensure_index_validates_schema_created_by_concurrent_initializer() {
    let (fake, provider) = built(RedisContextBuilder::overwrite_index).await;
    fake.once("FT.CREATE", Trouble::After(vec![other_index()]));
    let error = ask(&provider, "hello").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(fake.texts("FT.DROPINDEX"), Vec::<String>::new());
    // The next run looks again.
    fake.run(&["FT.DROPINDEX", "context"]);
    ask(&provider, "hello").await.unwrap();
    assert_eq!(fake.commands("FT.CREATE").len(), 2);
}

#[tokio::test]
async fn test_validate_schema_compatibility_raises_for_significant_mismatch() {
    let (fake, provider) = built(|memory| memory).await;
    fake.change(|data| {
        data.run(&other_index());
    });
    let error = ask(&provider, "hello").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = "Delete the existing index and its context hashes";
    assert!(error.message().contains(text), "{error}");
}

/// The names come from the settings. What a message says about them does not count.
#[tokio::test]
async fn test_add_vectorizes_documents_and_applies_defaults() {
    let embedder = Embedder::each([vec![1.0, 2.0], vec![3.0, 4.0]]);
    let (fake, provider) = built(|memory| {
        let memory = memory.application_id("app-1").agent_id("agent-1");
        memory.embedder("embedding", 2, embedder.clone())
    })
    .await;
    let mut first = Message::user("first");
    for name in ["application_id", "user_id", "af_scope_v1_user_id"] {
        first = first.with_property(name, "caller");
    }
    let input = vec![first, Message::user("second")];
    finish(&provider, input, vec![]).await.unwrap();
    let keys = fake
        .commands("HSET")
        .into_iter()
        .map(|command| String::from_utf8(command[1].clone()).unwrap());
    let hashes: Vec<_> = keys.map(|key| fake.hash(&key)).collect();
    let texts: Vec<_> = hashes.iter().map(|hash| &hash["content"]).collect();
    assert_eq!(texts, ["first", "second"]);
    for (name, value, token) in [
        (
            "application_id",
            "app-1",
            "1cc43ca29402bfe8d8d50b51e274bc04e53ae7bdb9d8af06bd6efa42e0f7628e",
        ),
        (
            "agent_id",
            "agent-1",
            "69e26482b49177eb8e7a421683f71bb5482b9365646228d09445b85388026389",
        ),
        ("user_id", "user-1", USER),
        (
            "thread_id",
            "session-1",
            "e8311748a4d03f343057399fdf469f4b8233d64d265e56c46dfe1278944686bf",
        ),
        (
            "conversation_id",
            "session-1",
            "a0f9ed214cbba3bda4b171d1a5c3116093ec5f4850d7dca1d19543555b2f5b3d",
        ),
    ] {
        assert_eq!(hashes[0][name], value);
        assert_eq!(hashes[0][&format!("af_scope_v1_{name}")], token);
    }
    assert!(hashes.iter().all(|hash| hash.contains_key("embedding")));
    let texts = ["first", "second"].map(Content::text).to_vec();
    let size = EmbeddingOptions::new().dimensions(2);
    assert_eq!(embedder.calls(), [(texts, size)]);
}

#[tokio::test]
async fn test_after_run_stores_vectors_in_configured_dtype() {
    type Encode = fn(f32) -> Vec<u8>;

    let numbers = [[1.5_f32, -2.25], [3.125, 4.5]];
    let half = |number: f32| f16::from_f32(number).to_le_bytes().to_vec();
    let brain = |number: f32| bf16::from_f32(number).to_le_bytes().to_vec();
    let single = |number: f32| number.to_le_bytes().to_vec();
    let double = |number: f32| f64::from(number).to_le_bytes().to_vec();
    let encodings: [(Element, &str, usize, Encode); 4] = [
        (Element::Float16, "FLOAT16", 4, half),
        (Element::Float32, "FLOAT32", 8, single),
        (Element::Float64, "FLOAT64", 16, double),
        (Element::Other("bfloat16".to_owned()), "BFLOAT16", 4, brain),
    ];
    for (element, name, size, encode) in encodings {
        let embedder = Embedder::each(numbers.map(Vec::from));
        let (fake, provider) = built(|memory| {
            let memory = memory.embedder("embedding", 2, embedder.clone());
            memory.element(element)
        })
        .await;
        let input = vec![Message::user("I prefer tea")];
        let answer = vec![Message::assistant("I'll remember that")];
        finish(&provider, input, answer).await.unwrap();
        let create = fake.texts("FT.CREATE").remove(0);
        assert!(create.contains(&format!(" TYPE {name} ")), "{create}");
        assert_eq!(fake.commands("EXEC").len(), 1);
        let writes = fake.commands("HSET");
        assert_eq!(writes.len(), 2);
        for (command, numbers) in writes.iter().zip(numbers) {
            let place = std::str::from_utf8(&command[1]).unwrap();
            let Some(Entry::Hash(hash)) = fake.entry(place) else {
                panic!("no hash");
            };
            let expected: Vec<u8> = numbers.into_iter().flat_map(encode).collect();
            assert_eq!(hash["embedding"].len(), size);
            assert_eq!(hash["embedding"], expected, "{name}");
        }
        assert_eq!(embedder.calls().len(), 1);
    }
}

/// The words of a question as the search has them: next to the query and not in it.
fn searched(fake: &Fake, command: &str) -> Vec<String> {
    let command = last(fake, command);
    let query = String::from_utf8(command[0].clone()).unwrap();
    let params = params(&command).into_iter();
    let words: Vec<_> = params
        .filter(|(name, _)| name.starts_with('w'))
        .map(|(_, word)| String::from_utf8(word).unwrap())
        .collect();
    let names: Vec<_> = (0..words.len()).map(|word| format!("$w{word}")).collect();
    let expected = format!("@content:({})", names.join(" | "));
    assert!(query.contains(&expected), "{query}");
    words
}

/// The index cuts `e.g.` into `e` and `g`. Python asks for `e.g.` as one word, and that finds nothing.
#[tokio::test]
async fn test_redis_search_drops_query_syntax_in_user_text() {
    let (fake, provider) = built(|memory| memory).await;
    for (question, words) in [
        ("Why ?", vec!["why"]),
        ("ps aux | grep python", vec!["ps", "aux", "grep", "python"]),
        ("Is it A | B?", vec!["is", "it", "a", "b"]),
        ("Run ` ls ` please", vec!["run", "ls", "please"]),
        ("| name | age |", vec!["name", "age"]),
        ("see e.g. v1.2", vec!["see", "e", "g", "v1", "2"]),
    ] {
        ask(&provider, question).await.unwrap();
        assert_eq!(searched(&fake, "FT.SEARCH"), words, "{question}");
    }
}

#[tokio::test]
async fn test_redis_search_only_syntax_chars_returns_no_results() {
    let (fake, provider) = built(|memory| memory).await;
    assert_eq!(ask(&provider, " ? | ` ").await.unwrap(), []);
    assert_eq!(fake.texts("FT.SEARCH"), Vec::<String>::new());
}

#[tokio::test]
async fn test_redis_search_drops_syntax_for_hybrid_query() {
    let embedder = Embedder::new(vec![0.1; 128]);
    let (fake, provider) = built(|memory| memory.embedder("embedding", 128, embedder)).await;
    ask(&provider, "ps aux | grep python").await.unwrap();
    let words = ["ps", "aux", "grep", "python"];
    assert_eq!(searched(&fake, "FT.AGGREGATE"), words);
    assert_eq!(fake.commands("FT.AGGREGATE").len(), 1);
}

#[tokio::test]
async fn test_search_all_collects_paginated_batches() {
    let (fake, provider) = built(|memory| memory).await;
    let texts: Vec<_> = (0..250).map(|number| format!("memory {number}")).collect();
    let all: Vec<_> = texts.iter().map(String::as_str).collect();
    remember(&provider, &all).await;
    remember(
        &memory(&fake).user_id("other").build().unwrap(),
        &["secret"],
    )
    .await;
    let found = provider.all().await.unwrap();
    let found: Vec<_> = found.iter().map(|memory| memory.text.as_str()).collect();
    assert_eq!(found, all);
    let searches = fake.texts("FT.SEARCH");
    assert!(searches.len() > 1);
    assert!(searches[0].contains(&format!("@af_scope_v1_user_id:{{{USER}}}")));
    assert!(!searches[0].contains("user-1"));
}
