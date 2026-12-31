//! Compaction after a middleware that put other messages in the place of the ones of the caller.

use agent_framework_compaction::{annotate, from_groups};
use agent_framework_core::transcript::{Entry, MessageList};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, ChatContext, CompactionStrategy, MiddlewareSet, from_fn};
use agent_framework_testkit::{FakeClient, Logs};

use super::{Compacts, all, direct, tool_text};

const SUMMARY: &str = "<summary of earlier conversation>";

/// Puts these messages in the place of the result of the tool. Only when they are registered, the list knows what they stand for.
fn replace_tool(messages: &mut MessageList, texts: &[&str], is_registered: bool) {
    let is_tool = |entry: &Entry| entry.message.role.as_str() == "tool";
    let place = messages.entries().iter().position(is_tool).unwrap();
    let rest = texts[1..].iter().map(|text| Message::user(*text));
    let new = [tool_text(texts[0])].into_iter().chain(rest);
    if is_registered {
        messages.replace_range(place..place + 1, new);
    } else {
        messages.remove(place);
        for (number, message) in new.enumerate() {
            messages.insert(place + number, message);
        }
    }
}

/// Runs the middleware that replaces, one for each list of texts, and then the strategy.
fn chain(
    replacements: &[&'static [&'static str]],
    is_registered: bool,
    strategy: impl CompactionStrategy + 'static,
) -> MiddlewareSet {
    let mut set = MiddlewareSet::new();
    for texts in replacements.iter().copied() {
        set = set.with_chat(from_fn(move |context: &mut ChatContext, next| {
            replace_tool(&mut context.request.messages, texts, is_registered);
            Box::pin(async move { next.run(context).await })
        }));
    }
    set.with_chat(Compacts::new(strategy))
}

/// Writes one summary of all messages but the last one.
fn all_but_latest() -> impl CompactionStrategy {
    from_groups("all_but_latest", |groups| {
        let mut old: Vec<_> = groups.visible().map(|group| group.index()).collect();
        old.pop();
        groups.summarize(&old, "summary_1", SUMMARY, "test_compaction");
    })
}

fn talk() -> Vec<Message> {
    let texts = [Message::user("q1"), tool_text("tool output")];
    texts.into_iter().chain([Message::user("q2")]).collect()
}

/// The summary that stands for a message of the conversation.
fn summary_of(entry: &Entry) -> Option<&str> {
    entry.marks.group.as_ref()?.summarized_by.as_deref()
}

#[tokio::test]
async fn test_chat_middleware_reconciles_recorded_message_replacements() {
    for is_registered in [true, false] {
        for is_streamed in [false, true] {
            let logs = Logs::start();
            let texts: &[&str] = &["tool text", "promoted rich content"];
            let middleware = chain(&[texts], is_registered, all_but_latest());
            let client = FakeClient::default();
            let play = direct(&client).messages(talk()).middleware(middleware);
            let end = play.run(is_streamed).await.end.unwrap();
            let refused: Vec<_> = (logs.warnings().into_iter())
                .filter(|line| line.starts_with("Rejected 1 compaction summary message"))
                .collect();
            let entries = end.conversation.entries();
            // The model saw the summary in each case.
            let [request] = client.requests().try_into().unwrap();
            let sent: Vec<_> = request.messages.visible().map(Message::text).collect();
            assert_eq!(sent, [SUMMARY, "q2"]);
            if !is_registered {
                assert_eq!(all(&end), ["q1", "tool output", "q2"]);
                assert!(!entries.iter().any(Entry::is_excluded));
                let [line] = refused.as_slice() else {
                    panic!("{refused:?}");
                };
                assert!(line.contains("compaction_rejected_summary_count"), "{line}");
                assert!(
                    !["q1", "tool output", "q2"]
                        .iter()
                        .any(|text| line.contains(text))
                );
                continue;
            }
            assert_eq!(all(&end), [SUMMARY, "q1", "tool output", "q2"]);
            assert_eq!(refused, [""; 0]);
            for source in &entries[1..3] {
                assert!(source.is_excluded());
                let reason = source.marks.exclude_reason.as_deref();
                assert_eq!(reason, Some("test_compaction"));
                assert_eq!(summary_of(source), Some("summary_1"));
            }
            assert!(!entries[3].is_excluded());
        }
    }
}

#[tokio::test]
async fn test_chat_middleware_reconciles_transitive_message_replacements() {
    let texts: [&[&str]; 2] = [&["first replacement"], &["second replacement"]];
    let middleware = chain(&texts, true, all_but_latest());
    let client = FakeClient::default();
    let play = direct(&client).messages(talk()).middleware(middleware);
    let end = play.whole().await.unwrap();
    let entries = end.conversation.entries();
    assert_eq!(entries[0].message.message_id.as_deref(), Some("summary_1"));
    assert_eq!(entries[2].message.text(), "tool output");
    assert!(entries[2].is_excluded());
    assert_eq!(summary_of(&entries[2]), Some("summary_1"));
}

/// A strategy that writes the marks itself, as a program can do it.
struct Marks<F>(F);

impl<F: Fn(&mut MessageList) + Send + Sync> CompactionStrategy for Marks<F> {
    fn name(&self) -> &'static str {
        "marks"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        annotate(messages, None);
        (self.0)(messages);
        Box::pin(std::future::ready(Ok(true)))
    }
}

/// Writes a summary at this place, and hides the messages that it covers.
fn cover(messages: &mut MessageList, place: usize, id: &str, text: &str, covered: &[&str]) {
    for entry in messages.entries_mut() {
        if covered.contains(&entry.message.message_id.as_deref().unwrap_or_default()) {
            entry.marks.excluded = true;
            entry.marks.group.as_mut().unwrap().summarized_by = Some(id.to_owned());
        }
    }
    messages.insert(place, Message::user(text).with_id(id));
    annotate(messages, None);
    let mark = messages.entries_mut()[place].marks.group.as_mut();
    mark.unwrap().summary_of_messages = covered.iter().map(|&id| id.to_owned()).collect();
}

fn id_at(messages: &MessageList, place: usize) -> String {
    let message = &messages.entries()[place].message;
    message.message_id.clone().unwrap()
}

const FRAGMENTS: &[&str] = &["tool fragment", "promoted fragment"];

fn short_talk() -> Vec<Message> {
    vec![tool_text("tool output"), Message::user("q2")]
}

/// The summary covers only the first part of what stands for one message, so the message would be lost in part.
#[tokio::test]
async fn test_chat_middleware_rejects_partial_replacement_coverage() {
    let logs = Logs::start();
    let first = Marks(|messages: &mut MessageList| {
        let id = id_at(messages, 0);
        cover(messages, 0, "summary_1", "<partial summary>", &[&id]);
    });
    let middleware = chain(&[FRAGMENTS], true, first);
    let client = FakeClient::default();
    let play = direct(&client)
        .messages(short_talk())
        .middleware(middleware);
    let end = play.whole().await.unwrap();
    assert_eq!(all(&end), ["tool output", "q2"]);
    assert!(!end.conversation.entries().iter().any(Entry::is_excluded));
    let warnings = logs.warnings();
    let is_told = |line: &String| line.starts_with("Rejected 1 compaction summary message");
    assert!(warnings.iter().any(is_told), "{warnings:?}");
}

/// Each part has its own summary, and one summary covers both of them. So nothing is lost.
#[tokio::test]
async fn test_chat_middleware_accepts_nested_complete_replacement_coverage() {
    let logs = Logs::start();
    let nested = Marks(|messages: &mut MessageList| {
        let ids = [id_at(messages, 0), id_at(messages, 1)];
        cover(
            messages,
            0,
            "summary_inner_1",
            "<inner summary 1>",
            &[&ids[0]],
        );
        cover(
            messages,
            1,
            "summary_inner_2",
            "<inner summary 2>",
            &[&ids[1]],
        );
        let inner = ["summary_inner_1", "summary_inner_2"];
        cover(messages, 0, "summary_outer", "<outer summary>", &inner);
    });
    let middleware = chain(&[FRAGMENTS], true, nested);
    let client = FakeClient::default();
    let play = direct(&client)
        .messages(short_talk())
        .middleware(middleware);
    let end = play.whole().await.unwrap();
    // Python drops the inner summaries. Here they are hidden.
    let entries = end.conversation.entries().iter();
    let kept: Vec<_> = entries
        .filter(|entry| !entry.message.text().starts_with("<inner"))
        .collect();
    let texts: Vec<_> = kept.iter().map(|entry| entry.message.text()).collect();
    assert_eq!(texts, ["<outer summary>", "tool output", "q2"]);
    assert_eq!(super::shown(&end), ["<outer summary>", "q2"]);
    assert!(kept[1].is_excluded());
    assert_eq!(summary_of(kept[1]), Some("summary_outer"));
    let warnings = logs.warnings();
    assert!(
        !warnings.iter().any(|line| line.starts_with("Rejected ")),
        "{warnings:?}"
    );
}

/// Nobody can say which of the two the hidden message means.
#[tokio::test]
async fn test_chat_middleware_rejects_duplicate_summary_ids() {
    let logs = Logs::start();
    let twice = Marks(|messages: &mut MessageList| {
        let id = id_at(messages, 0);
        cover(messages, 0, "summary_1", "<summary 1>", &[&id]);
        cover(messages, 0, "summary_1", "<summary 0>", &[&id]);
    });
    let client = FakeClient::default();
    let messages = vec![Message::user("q1"), Message::user("q2")];
    let middleware = chain(&[], true, twice);
    let play = direct(&client).messages(messages).middleware(middleware);
    let end = play.whole().await.unwrap();
    assert_eq!(all(&end), ["q1", "q2"]);
    assert!(!end.conversation.entries()[0].is_excluded());
    let warnings = logs.warnings();
    let is_told = |line: &String| line.starts_with("Rejected 2 compaction summary message");
    assert!(warnings.iter().any(is_told), "{warnings:?}");
}
