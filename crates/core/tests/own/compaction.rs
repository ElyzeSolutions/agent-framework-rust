//! What a strategy of compaction gets, and a summary that is made beside the run.

use agent_framework_core::transcript::{MessageList, Origin, Transcript};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{
    BoxFuture, CompactionContext, CompactionStrategy, ModelCallInfo, PreparedCompaction,
};

/// Has only what each strategy must have.
struct HideFirst;

impl CompactionStrategy for HideFirst {
    fn name(&self) -> &'static str {
        "hide_first"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        messages.entries_mut()[0].marks.exclude("first");
        Box::pin(std::future::ready(Ok(true)))
    }
}

/// Makes a summary of all messages before the last one.
struct Summary;

impl CompactionStrategy for Summary {
    fn name(&self) -> &'static str {
        "summary"
    }

    fn compact<'a>(&'a self, _: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(std::future::ready(Ok(false)))
    }

    fn compact_with<'a>(
        &'a self,
        messages: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<bool>> {
        let is_long = context
            .token_limit
            .is_some_and(|limit| context.fixed_tokens >= limit);
        if is_long {
            messages.clear();
        }
        Box::pin(std::future::ready(Ok(is_long)))
    }

    fn prepare<'a>(
        &'a self,
        messages: MessageList,
        _: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<Option<PreparedCompaction>>> {
        let ids = messages
            .visible()
            .filter_map(|message| message.message_id.clone());
        let mut covers: Vec<_> = ids.collect();
        covers.pop();
        let prepared = PreparedCompaction::new(Message::assistant("short"), covers);
        Box::pin(std::future::ready(Ok(Some(prepared))))
    }

    fn apply(&self, prepared: &PreparedCompaction, messages: &mut MessageList) -> bool {
        if !prepared.fits(messages) {
            return false;
        }
        for entry in messages.entries_mut() {
            let id = entry.message.message_id.as_ref();
            if id.is_some_and(|id| prepared.covers.contains(id)) {
                entry.marks.exclude("summary");
            }
        }
        messages.insert(0, prepared.summary.clone());
        true
    }
}

fn list(ids: &[&str]) -> MessageList {
    let mut run = Transcript::new();
    for id in ids {
        run.push(Message::user(*id).with_id(*id), Origin::Input);
    }
    run.for_call()
}

fn texts(messages: &MessageList) -> Vec<String> {
    messages.visible().map(Message::text).collect()
}

#[tokio::test]
async fn a_strategy_without_the_new_methods_works_as_before() {
    let context = CompactionContext::new(ModelCallInfo::default());
    let mut messages = list(&["a", "b"]);
    let strategy: &dyn CompactionStrategy = &HideFirst;
    let prepared = strategy.prepare(messages.clone(), &context).await.unwrap();
    assert_eq!(prepared, None);
    let other = PreparedCompaction::new(Message::assistant("short"), vec!["a".to_owned()]);
    assert!(!strategy.apply(&other, &mut messages));
    assert_eq!(texts(&messages), ["a", "b"]);
    assert!(
        strategy
            .compact_with(&mut messages, &context)
            .await
            .unwrap()
    );
    assert_eq!(texts(&messages), ["b"]);
}

#[tokio::test]
async fn a_strategy_sees_the_limit_and_the_tokens_that_are_not_messages() {
    let call = ModelCallInfo {
        index: 3,
        ..ModelCallInfo::default()
    };
    let mut context = CompactionContext::new(call);
    let mut messages = list(&["a"]);
    assert!(!Summary.compact_with(&mut messages, &context).await.unwrap());
    context.token_limit = Some(100);
    context.fixed_tokens = 100;
    assert!(Summary.compact_with(&mut messages, &context).await.unwrap());
    assert_eq!(context.call.index, 3);
}

#[tokio::test]
async fn a_prepared_summary_of_other_messages_is_thrown_away() {
    let context = CompactionContext::default();
    let copy = list(&["a", "b", "c"]);
    let prepared = Summary.prepare(copy, &context).await.unwrap().unwrap();
    let line = serde_json::to_string(&prepared).unwrap();
    let prepared: PreparedCompaction = serde_json::from_str(&line).unwrap();

    let mut later = list(&["a", "b", "c", "d"]);
    assert!(Summary.apply(&prepared, &mut later));
    assert_eq!(texts(&later), ["short", "c", "d"]);
    assert!(!Summary.apply(&prepared, &mut later), "only one time");

    for ids in [["a", "x", "c"], ["b", "a", "c"]] {
        let mut changed = list(&ids);
        assert!(!Summary.apply(&prepared, &mut changed));
        assert_eq!(texts(&changed), ids);
    }
    // Nobody can say which of the two messages the summary is about, also when one is hidden or gone.
    let mut twice = list(&["a", "b", "c", "a"]);
    assert!(!prepared.fits(&twice));
    twice.entries_mut()[3].marks.exclude("old");
    assert!(!prepared.fits(&twice));
    twice.remove(3);
    assert!(!prepared.fits(&twice));
    let nothing = PreparedCompaction::new(Message::assistant("short"), Vec::new());
    assert!(!nothing.fits(&list(&["a"])));
}
