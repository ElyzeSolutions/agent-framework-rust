//! The rule of each history store: what it accepts it gives back, unchanged and in order.

use agent_framework_core::types::{Content, ErrorKind, Message, Role};
use agent_framework_core::{HistoryStore, Session};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::reloaded;

/// Saves many kinds of messages in a store, and checks after each save what the store gives back.
///
/// - A save that works adds all its messages behind the ones that are there.
/// - A save that fails adds none, and the ones that are there stay readable.
/// - Only an id can be new, when the message had none or an empty one.
///
/// `open` makes a store over the same place, as another process does. Between a save and a load the session is written and read, so a
/// history in the session keeps the rule too. Use a place and a session without messages.
///
/// # Panics
///
/// The store does not keep the rule.
pub async fn check_history_rule<S: HistoryStore>(open: impl Fn() -> S, session: Session) {
    let mut rule = Rule {
        open,
        session,
        kept: Vec::new(),
    };
    for (name, save) in ordinary() {
        let is_kept = rule.save(name, &save).await;
        assert!(is_kept, "{name}: each store must take it");
    }
    for save in unreadable() {
        rule.save("a message without a good JSON form", &save).await;
    }
    let mut deepest = 0;
    for lists in 90..135 {
        // A good message goes before the deep one: both are saved, or none.
        let save = [
            Message::user(format!("before {lists}")).with_id(format!("before {lists}")),
            Message::assistant("deep")
                .with_id(format!("deep {lists}"))
                .with_property("tree", tree(lists)),
        ];
        if rule.save("a deep message", &save).await {
            deepest = lists;
        }
    }
    assert!(deepest >= 100, "only {deepest} lists inside each other");
}

struct Rule<F> {
    open: F,
    session: Session,
    kept: Vec<Message>,
}

impl<S: HistoryStore, F: Fn() -> S> Rule<F> {
    /// Saves, and compares everything that the store has then. The answer is false when the store refused.
    async fn save(&mut self, name: &str, messages: &[Message]) -> bool {
        let saved = (self.open)().save(&self.session, messages).await;
        let is_saved = match saved {
            Ok(()) => {
                self.kept.extend_from_slice(messages);
                true
            }
            Err(error) => {
                let is_clear = matches!(error.kind(), ErrorKind::Storage | ErrorKind::InvalidValue);
                assert!(is_clear, "{name}: {error}");
                false
            }
        };
        self.session = reloaded(&self.session);
        let loaded = (self.open)().load(&self.session).await;
        let loaded = loaded.unwrap_or_else(|error| {
            // The store took a message that it cannot give back.
            assert_eq!(error.to_string(), "", "{name}: the history is unreadable");
            Vec::new()
        });
        let texts = |messages: &[Message]| -> Vec<String> {
            let text = |message: &Message| message.text().chars().take(40).collect();
            messages.iter().map(text).collect()
        };
        assert_eq!(texts(&loaded), texts(&self.kept), "{name}");
        for (mut loaded, kept) in loaded.into_iter().zip(&self.kept) {
            if kept.message_id.as_deref().is_none_or(str::is_empty) {
                loaded.message_id.clone_from(&kept.message_id);
            }
            assert_eq!(Some(loaded), as_stored(kept), "{name}");
        }
        is_saved
    }
}

/// The message without what never goes into JSON, for example the real text of an error.
fn as_stored(message: &Message) -> Option<Message> {
    Message::deserialize(serde_json::to_value(message).ok()?).ok()
}

fn ordinary() -> Vec<(&'static str, Vec<Message>)> {
    let turn = |id: &str, question: &str, answer: &str| {
        vec![
            Message::user(question).with_id(id),
            Message::assistant(answer).with_id(id),
        ]
    };
    let mut saves = vec![
        ("empty ids", turn("", "one", "first answer")),
        ("empty ids again", turn("", "two", "second answer")),
        ("one id for a turn", turn("same", "three", "third answer")),
    ];
    // Without an id, a person can still say the same thing again.
    for _ in 0..3 {
        saves.push(("a repeated word", vec!["yes".into()]));
    }
    // Faster than the clock.
    for number in 0..20 {
        let text = |part: &str| format!("{part} {number}");
        let save = vec![
            Message::user(text("question")),
            Message::assistant(text("call")),
            Message::assistant(text("answer")),
        ];
        saves.push(("many fast saves", save));
    }
    let mut failed = Content::function_result("c1", "failed");
    if let agent_framework_core::types::ContentKind::FunctionResult(result) = &mut failed.kind {
        result.exception = Some("the real text".to_owned());
    }
    let special = json!({
        "numbers": [u64::MAX, i64::MIN, 0.1, -0.0, 1e23, 5e-324, f64::MAX],
        "nothing": null,
        "": {"": []},
        "text": "\u{0}\u{7f}\u{2028}\r\n\\\"' \u{1f600} e\u{301}",
    });
    saves.push((
        "special values",
        vec![
            Message::user("  spaces \n").with_property("values", special),
            Message::new(Role::from("critic"), Vec::new()),
            Message::new(
                Role::ASSISTANT,
                vec![Content::function_call("c1", "f", "{not json")],
            ),
            Message::tool(vec![failed]),
            Message::assistant("é".repeat(100_000)),
        ],
    ));
    saves
}

/// Values that Rust can hold, but that have no good JSON form.
fn unreadable() -> Vec<Vec<Message>> {
    let labeled = |label: Value| {
        let mut call = Content::function_call("c1", "f", "{}");
        call.additional_properties
            .insert("server_label".to_owned(), label);
        call
    };
    let mut named = labeled("one".into());
    if let agent_framework_core::types::ContentKind::FunctionCall(call) = &mut named.kind {
        call.server_name = Some("two".to_owned());
    }
    let contents = [labeled(json!(1)), named];
    let save = |(number, content): (usize, Content)| {
        vec![
            Message::user("a good one").with_id(format!("good {number}")),
            Message::new(Role::ASSISTANT, vec![content]).with_id(format!("bad {number}")),
        ]
    };
    contents.into_iter().enumerate().map(save).collect()
}

/// Lists inside each other.
fn tree(lists: usize) -> Value {
    (0..lists).fold(Value::Null, |inner, _| json!([inner]))
}
