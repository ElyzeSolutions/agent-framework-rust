use std::sync::Arc;

use agent_framework_compaction::{
    CompactionProvider, SummarizationStrategy, ToolResultCompactionStrategy, annotate,
};
use agent_framework_core::transcript::{Entry, GroupKind, GroupMark, MessageList, Origin};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, CompactionStrategy, ContextProvider, Turn};

use crate::support::client::FakeClient;
use crate::support::{assistant, call, context_of, messages_of, result, user};

/// Runs the strategy on the context of these providers.
async fn compacted(
    strategy: impl CompactionStrategy + 'static,
    sources: impl IntoIterator<Item = (&str, Vec<Message>)>,
) -> Turn {
    let mut turn = Turn::default();
    for (source, messages) in sources {
        turn.add_messages(source, messages);
    }
    let provider = CompactionProvider::new().with_before(Arc::new(strategy));
    provider.before_run(&mut turn).await.unwrap();
    turn
}

fn users(texts: &[&str]) -> Vec<Message> {
    texts.iter().map(|text| user(text)).collect()
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

fn sources(turn: &Turn) -> Vec<&str> {
    turn.context().iter().map(|(source, _)| &**source).collect()
}

fn source_mark(message: &Message) -> &str {
    message.additional_properties["_attribution"]["source_id"]
        .as_str()
        .unwrap()
}

/// Puts notes at these places.
struct InsertNotes(Vec<(usize, &'static str)>);

impl CompactionStrategy for InsertNotes {
    fn name(&self) -> &'static str {
        "InsertNotes"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        for (place, text) in &self.0 {
            messages.insert(*place, assistant(text));
        }
        Box::pin(async { Ok(true) })
    }
}

#[tokio::test]
async fn test_compaction_provider_before_run_keeps_summary_in_summarized_source() {
    let private = vec![call("c1"), result("c1", "secret"), assistant("done")];
    let sources = [
        ("public", vec![user("hello"), assistant("hi")]),
        ("private", private),
    ];
    let turn = compacted(ToolResultCompactionStrategy::new(0), sources).await;

    assert_eq!(self::sources(&turn), ["public", "private"]);
    assert_eq!(texts(&context_of(&turn, "public")), ["hello", "hi"]);
    let private = context_of(&turn, "private");
    assert_eq!(private.len(), 2);
    assert!(private[0].text().contains("secret"));
    assert_eq!(source_mark(&private[0]), "private");
    assert_eq!(private[1].text(), "done");
}

#[tokio::test]
async fn test_compaction_provider_before_run_isolates_multi_source_summary() {
    let strategy = SummarizationStrategy::new(FakeClient::saying("summarized context"));
    let strategy = strategy.with_target_count(2).unwrap().with_threshold(0);
    let private = vec![
        user("private question"),
        assistant("private answer"),
        user("recent question"),
        assistant("recent answer"),
    ];
    let sources = [
        ("public", users(&["public 0", "public 1"])),
        ("private", private),
    ];
    let turn = compacted(strategy, sources).await;

    // A provider without a message has no list here. Python keeps an empty one.
    assert_eq!(self::sources(&turn), ["compaction", "private"]);
    assert_eq!(context_of(&turn, "public"), []);
    let summary = context_of(&turn, "compaction");
    assert_eq!(texts(&summary), ["summarized context"]);
    assert_eq!(source_mark(&summary[0]), "compaction");
    assert_eq!(
        texts(&context_of(&turn, "private")),
        ["recent question", "recent answer"]
    );
}

#[tokio::test]
async fn test_compaction_provider_before_run_isolates_synthetic_message_without_provenance() {
    let turn = compacted(
        InsertNotes(vec![(0, "note")]),
        [("history", users(&["hello"]))],
    )
    .await;
    assert_eq!(sources(&turn), ["compaction", "history"]);
    assert_eq!(texts(&context_of(&turn, "compaction")), ["note"]);
    assert_eq!(texts(&context_of(&turn, "history")), ["hello"]);
}

#[tokio::test]
async fn test_compaction_provider_keeps_interleaved_projection_and_source_filters() {
    let notes = InsertNotes(vec![(1, "note 1"), (3, "note 2")]);
    let mut turn = compacted(notes, [("history", users(&["first", "middle", "last"]))]).await;
    assert_eq!(
        texts(&messages_of(&turn)),
        ["first", "note 1", "middle", "note 2", "last"]
    );
    assert_eq!(
        texts(&context_of(&turn, "history")),
        ["first", "middle", "last"]
    );
    assert_eq!(
        texts(&context_of(&turn, "compaction")),
        ["note 1", "note 2"]
    );

    let mut context = turn.take_context();
    for (_, messages) in &mut context {
        messages.retain(|message| message.text() != "middle");
    }
    turn.set_context(context);
    turn.add_messages("history", users(&["later"]));
    assert_eq!(
        texts(&messages_of(&turn)),
        ["first", "note 1", "note 2", "last", "later"]
    );
}

/// Hides the first message for `inner`, and `inner` and the second message for `outer`.
struct Nested {
    is_circle: bool,
}

impl CompactionStrategy for Nested {
    fn name(&self) -> &'static str {
        "Nested"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        annotate(messages, None);
        let entries = messages.entries_mut();
        for (entry, summary) in entries.iter_mut().zip(["inner", "outer"]) {
            entry.marks.exclude("test");
            entry.marks.group.as_mut().unwrap().summarized_by = Some(summary.to_owned());
        }
        let summary = |id: &str, by: Option<&str>| {
            let mut entry = Entry::new(
                Message {
                    message_id: Some(id.to_owned()),
                    ..assistant(id)
                },
                Origin::ThisCall,
            );
            let mut group = GroupMark::new(id, GroupKind::AssistantText, 0, false);
            group.summarized_by = by.map(str::to_owned);
            entry.marks.group = Some(group);
            entry
        };
        let mut inner = summary("inner", Some("outer"));
        inner.marks.exclude("test");
        let outer = summary("outer", self.is_circle.then_some("inner"));
        entries.extend([inner, outer]);
        Box::pin(async { Ok(true) })
    }
}

#[tokio::test]
async fn test_compaction_provider_resolves_nested_summary_sources() {
    for (second, is_circle, expected) in [
        ("first", false, "first"),
        ("second", false, "compaction"),
        ("first", true, "compaction"),
    ] {
        let sources = [("first", users(&["one"])), (second, users(&["two"]))];
        let turn = compacted(Nested { is_circle }, sources).await;
        assert_eq!(texts(&context_of(&turn, expected)), ["outer"]);
        assert_eq!(messages_of(&turn).len(), 1);
    }
}
