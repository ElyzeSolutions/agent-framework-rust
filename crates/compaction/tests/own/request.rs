//! The budget of a complete request.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_compaction::{
    AgentTriggeredCompactionStrategy, OverBudget, RequestCounter, SlidingWindowStrategy,
    ToolResultCompactionStrategy, TruncationStrategy, check_history_is_local,
};
use agent_framework_core::transcript::Tokenizer;
use agent_framework_core::types::{ErrorKind, JsonMap, Message};
use agent_framework_core::{
    ChatOptions, ChatRequest, ClientInfo, CompactionStrategy, Instructions, Tool,
};
use serde_json::{Value, json};

use crate::talk::{answer, calls, hidden, run_of, texts};

/// One token for each letter. It counts its calls.
#[derive(Default)]
struct Letters(AtomicUsize);

impl Tokenizer for Letters {
    fn count(&self, text: &str) -> u64 {
        self.0.fetch_add(1, Ordering::Relaxed);
        text.chars().count() as u64
    }
}

fn weather() -> Tool {
    let schema = json!({"type": "object", "properties": {"city": {"type": "string"}}});
    Tool::with_schema(
        "weather",
        "Gives the weather.",
        schema,
        |_: JsonMap, _| async { "sunny" },
    )
}

fn request(messages: Vec<Message>) -> ChatRequest {
    ChatRequest::new(run_of(messages).for_call(), ChatOptions::default())
}

#[test]
fn a_request_has_more_than_its_messages() {
    let tokenizer = Arc::new(Letters::default());
    let counter = RequestCounter::new(Arc::clone(&tokenizer) as _);
    let mut request = request(vec![Message::user("hello")]);
    let bare = counter.count(&mut request);
    assert!(bare.messages > 5);
    assert_eq!(
        (bare.instructions, bare.tools, bare.answer_format),
        (0, 0, 0)
    );

    request.options.instructions = Some(Instructions::from("Be short."));
    request.options.tools = vec![weather()];
    let full = counter.count(&mut request);
    let schema = r#"{"type": "object", "properties": {"city": {"type": "string"}}}"#;
    assert_eq!(full.messages, bare.messages);
    assert_eq!(full.instructions, 9);
    assert_eq!(
        full.tools,
        (schema.len() + "weather".len() + "Gives the weather.".len()) as u64
    );
    assert_eq!(full.total(), full.messages + full.instructions + full.tools);

    let before = tokenizer.0.load(Ordering::Relaxed);
    assert_eq!(counter.count(&mut request), full);
    // Only the instructions are counted again.
    assert_eq!(tokenizer.0.load(Ordering::Relaxed), before + 1);

    let more = RequestCounter::new(tokenizer)
        .with_tokens_per_item(3)
        .count(&mut request);
    assert_eq!(more.total(), full.total() + 9);
}

/// So many tokens for each text.
struct Each(u64);

impl Tokenizer for Each {
    fn count(&self, _: &str) -> u64 {
        self.0
    }
}

/// An agent can count with one tokenizer and its layer before the client with another one. Only the own numbers fit to the limit.
#[tokio::test]
async fn a_count_of_another_tokenizer_does_not_count() {
    let mut request = request(vec![Message::user("hello")]);
    let small = RequestCounter::new(Arc::new(Each(5)));
    let large = RequestCounter::new(Arc::new(Each(20)));
    assert_eq!(small.count(&mut request).messages, 5);
    assert_eq!(large.count(&mut request).messages, 20);
    assert_eq!(small.fit(&mut request, 10, &[]).await.unwrap().total(), 5);
    let error = large.fit(&mut request, 10, &[]).await.unwrap_err();
    let detail = error.detail::<OverBudget>().unwrap();
    assert_eq!((detail.tokens.total(), detail.limit), (20, 10));
}

fn long_request() -> ChatRequest {
    request(vec![
        Message::user("old question"),
        calls(&["c"]),
        answer("c"),
        Message::assistant("old answer"),
        Message::user("new question"),
    ])
}

#[tokio::test]
async fn a_request_gets_only_as_much_compaction_as_it_needs() {
    let counter = RequestCounter::new(Arc::new(Letters::default()));
    let steps: Vec<Arc<dyn CompactionStrategy>> = vec![
        Arc::new(ToolResultCompactionStrategy::new(0)),
        Arc::new(SlidingWindowStrategy::new(1).unwrap()),
    ];
    let full = counter.count(&mut long_request()).total();

    let mut enough = long_request();
    assert_eq!(
        counter
            .fit(&mut enough, full, &steps)
            .await
            .unwrap()
            .total(),
        full
    );
    assert_eq!(hidden(enough.messages.entries()), [0; 0]);

    let mut little = long_request();
    let left = counter.fit(&mut little, full - 1, &steps).await.unwrap();
    assert!(left.total() < full);
    assert_eq!(
        texts(&little.messages),
        [
            "old question",
            "[Tool results: look: result of c]",
            "old answer",
            "new question"
        ]
    );

    let mut small = long_request();
    counter
        .fit(&mut small, left.total() - 1, &steps)
        .await
        .unwrap();
    assert_eq!(texts(&small.messages), ["new question"]);
}

#[tokio::test]
async fn a_request_that_is_still_too_large_is_an_error_with_numbers() {
    let counter = RequestCounter::new(Arc::new(Letters::default()));
    let steps: Vec<Arc<dyn CompactionStrategy>> =
        vec![Arc::new(TruncationStrategy::new(1, 1).unwrap())];
    let error = counter
        .fit(&mut long_request(), 10, &steps)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    let detail = error.detail::<OverBudget>().unwrap();
    assert_eq!(detail.limit, 10);
    assert!(detail.tokens.total() > 10);
}

#[test]
fn the_agent_can_ask_for_compaction_only_with_a_local_history() {
    let strategy =
        AgentTriggeredCompactionStrategy::new(ToolResultCompactionStrategy::new(0)).unwrap();
    let with = |store: Option<bool>, name: &str, value: Value| {
        let mut options = ChatOptions {
            store,
            ..ChatOptions::default()
        };
        if !name.is_empty() {
            options.extra.insert(name.to_owned(), value);
        }
        options
    };
    let local = ClientInfo::default();
    let remote = ClientInfo {
        stores_by_default: true,
        continuation_options: &["previous_response_id"],
        ..ClientInfo::default()
    };
    let none = || with(None, "", Value::Null);
    for (client, options, is_allowed) in [
        (&local, none(), true),
        (&remote, none(), false),
        (&remote, with(Some(false), "", Value::Null), true),
        (&local, with(Some(true), "", Value::Null), false),
        (&local, with(None, "store", json!(true)), false),
        (&remote, with(None, "store", json!(false)), true),
        (
            &remote,
            with(Some(false), "previous_response_id", json!("resp_1")),
            false,
        ),
        (
            &remote,
            with(Some(false), "previous_response_id", Value::Null),
            true,
        ),
        (
            &local,
            with(None, "conversation_id", json!("conv_1")),
            false,
        ),
        (
            &local,
            ChatOptions {
                conversation_id: Some("conv_1".to_owned()),
                ..none()
            },
            false,
        ),
    ] {
        let answer = check_history_is_local(&strategy, client, &options);
        assert_eq!(answer.is_ok(), is_allowed, "{:?}", options.extra);
    }
    let other = TruncationStrategy::new(1, 1).unwrap();
    check_history_is_local(&other, &remote, &none()).unwrap();
}
