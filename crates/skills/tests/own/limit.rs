//! The limit for the texts of all loaded skills.

use std::sync::Arc;

use agent_framework_core::CompactionStrategy;
use agent_framework_core::transcript::{
    Change, GroupKind, GroupMark, MessageList, Origin, Tokenizer, Transcript,
};
use agent_framework_core::types::{Content, Message, ReasoningContent, Role};
use agent_framework_skills::LoadedSkillsLimit;

use crate::finished;

/// Each letter is a token.
struct Letters;

impl Tokenizer for Letters {
    fn count(&self, text: &str) -> u64 {
        text.len().try_into().unwrap()
    }
}

/// Hides above ten letters. The answer is the texts of the results that the model still sees.
async fn left(list: &mut MessageList) -> Vec<String> {
    let limit = LoadedSkillsLimit::new(10).with_tokenizer(Arc::new(Letters));
    let before = list.visible().count();
    let has_changed = limit.compact(list).await.unwrap();
    assert_eq!(has_changed, list.visible().count() < before);
    let contents = list.visible().flat_map(|message| &message.contents);
    let results = contents.filter_map(Content::as_function_result);
    results.map(|result| result.text().to_owned()).collect()
}

fn load(id: &str, text: &str) -> Vec<Message> {
    finished(id, "load_skill", text, Some(id)).to_vec()
}

fn answer() -> Vec<Message> {
    vec![Message::assistant("Done.")]
}

fn list(parts: impl IntoIterator<Item = Vec<Message>>) -> MessageList {
    parts.into_iter().flatten().collect()
}

#[tokio::test]
async fn at_the_limit_nothing_changes() {
    let mut list = list([load("a", "12345"), load("b", "67890"), answer()]);
    assert_eq!(left(&mut list).await, ["12345", "67890"]);
    assert!(list.take_changes().is_empty());
}

#[tokio::test]
async fn above_the_limit_the_oldest_texts_go() {
    let read = finished("b", "read_skill_resource", "1234567", Some("b")).to_vec();
    let mut list = list([
        load("a", "12345"),
        read,
        load("c", "890"),
        load("d", "x"),
        answer(),
    ]);
    assert_eq!(left(&mut list).await, ["890", "x"]);
}

#[tokio::test]
async fn other_tools_and_messages_stay() {
    let other = finished("b", "search", "a very long result", None).to_vec();
    let user = vec![Message::user("a very long question")];
    let mut list = list([user, load("a", "a very long text"), other, answer()]);
    assert_eq!(left(&mut list).await, ["a very long result"]);
    assert_eq!(list.visible().count(), 4);
}

/// Else the model never reads the text, and it loads the skill again and again.
#[tokio::test]
async fn a_text_that_the_model_has_not_answered_stays() {
    let mut list = list([load("a", "123456"), load("b", "a very long text")]);
    assert_eq!(left(&mut list).await, ["a very long text"]);
}

/// The same for the texts of a provider: they are no answer of the model.
#[tokio::test]
async fn all_texts_that_the_program_put_in_stay_for_the_first_call() {
    let mut transcript = Transcript::new();
    for message in [load("a", "1234567"), load("b", "1234567")].concat() {
        transcript.push(message, Origin::Context("agent_skills".into()));
    }
    transcript.push(Message::user("Hello"), Origin::Input);
    let mut first = transcript.for_call();
    assert_eq!(left(&mut first).await.len(), 2);
    transcript.push(Message::assistant("Hello"), Origin::Run);
    let mut second = transcript.for_call();
    assert_eq!(left(&mut second).await.len(), 1);
}

#[tokio::test]
async fn the_run_keeps_the_decision() {
    let mut transcript = Transcript::new();
    for message in [load("a", "1234567"), load("b", "1234567"), answer()].concat() {
        transcript.push(message, Origin::Run);
    }
    let mut call = transcript.for_call();
    left(&mut call).await;
    let changes = call.take_changes();
    assert!(changes.iter().all(|change| matches!(
        change,
        Change::Marks { marks, .. } if marks.exclude_reason.as_deref() == Some("skill_unload")
    )));
    transcript.apply(changes);
    assert_eq!(transcript.for_call().visible().count(), 3);
}

#[tokio::test]
async fn several_loads_of_one_answer_go_together() {
    let [first, second] = [load("a", "1234567"), load("b", "1234567")];
    let both =
        |place: usize| [&first[place], &second[place]].map(|message| message.contents.clone());
    let calls = Message::new(Role::ASSISTANT, both(0).concat());
    let one_result = vec![calls.clone(), Message::tool(both(1).concat())];
    let two_results = vec![calls, first[1].clone(), second[1].clone()];
    for messages in [one_result, two_results] {
        let mut list = list([messages, answer()]);
        assert_eq!(left(&mut list).await, [""; 0]);
        assert_eq!(list.visible().count(), 1);
    }
}

#[tokio::test]
async fn reasoning_goes_with_its_call() {
    let reasoning = ReasoningContent::default();
    let reasoning = Message::new(Role::ASSISTANT, vec![Content::from(reasoning)]);
    let mut list = list([vec![reasoning], load("a", "a very long text"), answer()]);
    assert_eq!(left(&mut list).await, [""; 0]);
    assert_eq!(list.visible().count(), 1);
}

/// A part of these messages is something else, so all of it stays.
#[tokio::test]
async fn a_load_with_something_else_stays() {
    let long = "a very long text";
    let mut with_text = load("a", long);
    with_text[0].contents.push(Content::text("I look."));
    let mut with_other_call = load("a", long);
    let other = finished("b", "search", "found", None);
    with_other_call[0]
        .contents
        .extend(other[0].contents.clone());
    with_other_call[1]
        .contents
        .extend(other[1].contents.clone());
    let failed = finished("a", "load_skill", long, None).to_vec();
    let open = load("a", long)[..1].to_vec();
    let mut asked = load("a", long);
    let request = Content::approval_request("1", asked[0].contents[0].clone());
    asked.insert(0, Message::new(Role::ASSISTANT, vec![request]));
    for messages in [with_text, with_other_call, failed, open, asked] {
        let mut list = list([messages, answer()]);
        let before = list.visible().count();
        left(&mut list).await;
        assert_eq!(list.visible().count(), before, "{list:?}");
    }
}

#[tokio::test]
async fn a_larger_group_of_another_strategy_stays_whole() {
    let mut list = list([load("a", "a very long text"), answer()]);
    let group = GroupMark::new("group", GroupKind::ToolCall, 0, false);
    for entry in list.entries_mut() {
        entry.marks.group = Some(group.clone());
    }
    assert_eq!(left(&mut list).await, ["a very long text"]);
}

#[tokio::test]
async fn without_a_tokenizer_four_letters_are_one_token() {
    let mut list = list([load("a", &"x".repeat(40)), answer()]);
    assert!(!LoadedSkillsLimit::new(10).compact(&mut list).await.unwrap());
    assert!(LoadedSkillsLimit::new(9).compact(&mut list).await.unwrap());
}

#[tokio::test]
#[ignore = "finding 3"]
async fn checking_eight_times_as_many_skill_loads_costs_less_than_thirty_times_as_much() {
    async fn elapsed(count: usize) -> std::time::Duration {
        let mut messages = list((0..count).map(|i| load(&i.to_string(), "text")));
        let limit = LoadedSkillsLimit::new(u64::MAX);
        let start = std::time::Instant::now();
        assert!(!limit.compact(&mut messages).await.unwrap());
        start.elapsed()
    }
    let small = elapsed(300).await.min(elapsed(300).await);
    let large = elapsed(2400).await.min(elapsed(2400).await);
    assert!(large < small * 30, "{small:?} vs {large:?}");
}
