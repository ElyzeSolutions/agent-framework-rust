//! The program puts the text of a skill into a run before the model asks for it.

use std::io::Error as IoError;
use std::sync::Arc;

use agent_framework_core::transcript::Marks;
use agent_framework_core::types::{Content, Error, FunctionResult, Message, Result, Role};
use agent_framework_core::{BoxFuture, ContextProvider, ToolContext, Turn, Values};
use agent_framework_skills::{
    PreloadSkills, SKILL_CONTEXT_NAME, Skill, SkillFrontmatter, SkillsProvider, loaded_skills,
};

use crate::{finished, skill};

const HISTORY: &str = "history";

/// A run that asks for these skills.
fn asks(names: &[&str]) -> Turn {
    let mut turn = Turn::default();
    turn.values = Values::new().with(PreloadSkills::new(names.iter().copied()));
    turn.input = vec![Message::user("Hello")];
    turn
}

/// Runs a provider with the skills `one` and `two`. The answer is the messages before the input.
async fn run(mut turn: Turn) -> Vec<Message> {
    let provider = SkillsProvider::new([skill("one", "1", "Text 1"), skill("two", "2", "Text 2")]);
    provider.before_run(&mut turn).await.unwrap();
    messages_of(&turn)
}

fn messages_of(turn: &Turn) -> Vec<Message> {
    let lists = turn.context().iter().map(|(_, messages)| messages.clone());
    lists.flatten().collect()
}

fn call_ids(messages: &[Message]) -> Vec<&str> {
    let contents = messages.iter().flat_map(|message| &message.contents);
    let calls = contents.filter_map(Content::as_function_call);
    calls.map(|call| call.call_id.as_str()).collect()
}

#[tokio::test]
async fn a_text_goes_in_as_a_finished_call() {
    let messages = run(asks(&["ONE"])).await;
    let [call, answer] = messages.as_slice() else {
        panic!("one call and one result: {messages:?}");
    };
    assert_eq!((&call.role, &answer.role), (&Role::ASSISTANT, &Role::TOOL));
    let body = call.contents[0].as_function_call().unwrap();
    assert_eq!(body.name, "load_skill");
    assert_eq!(body.arguments_map()["skill_name"], "one");
    let result = answer.contents[0].as_function_result().unwrap();
    assert_eq!(result.call_id, body.call_id);
    assert_eq!(result.text().matches("Text 1").count(), 1);
    let mark = &answer.contents[0].additional_properties[SKILL_CONTEXT_NAME];
    assert_eq!(mark, "one");
}

#[tokio::test]
async fn the_text_is_the_one_of_the_tool() {
    let provider = SkillsProvider::new([skill("one", "1", "Text 1")]);
    let mut turn = asks(&["one"]);
    provider.before_run(&mut turn).await.unwrap();
    let arguments = serde_json::json!({"skill_name": "one"});
    let from_tool = crate::call(&turn, "load_skill", arguments, ToolContext::default()).await;
    let messages = messages_of(&turn);
    let result = messages[1].contents[0].as_function_result().unwrap();
    assert_eq!(result.items, Some(from_tool.unwrap()));
}

#[tokio::test]
async fn each_skill_goes_in_one_time_and_in_the_order_of_the_program() {
    let messages = run(asks(&["two", "none", "one", "Two"])).await;
    assert_eq!(loaded_skills(&messages), ["two", "one"]);
    assert_eq!(call_ids(&messages), ["load_skill_1", "load_skill_2"]);
}

#[tokio::test]
async fn without_the_value_nothing_goes_in() {
    assert_eq!(run(Turn::default()).await, []);
    assert_eq!(run(asks(&[])).await, []);
}

#[tokio::test]
async fn a_text_that_is_there_does_not_come_again() {
    let mut turn = asks(&["one", "two"]);
    turn.add_messages(
        HISTORY,
        finished("load_skill_1", "load_skill", "Text 1", Some("one")),
    );
    let messages = run(turn).await;
    assert_eq!(loaded_skills(&messages), ["one", "two"]);
    // The id of the old call is taken.
    assert_eq!(call_ids(&messages), ["load_skill_1", "load_skill_2"]);
}

/// So the text of an active skill comes back after compaction.
#[tokio::test]
async fn a_text_that_compaction_hid_comes_again() {
    let mut old = finished("load_skill_1", "load_skill", "Text 1", Some("one"));
    for message in &mut old {
        let mut marks = Marks::default();
        marks.exclude("sliding_window");
        marks.write(&mut message.additional_properties);
    }
    let mut turn = asks(&["one"]);
    turn.add_messages(HISTORY, old);
    let messages = run(turn).await;
    assert_eq!(call_ids(&messages), ["load_skill_1", "load_skill_2"]);
}

#[tokio::test]
async fn nothing_comes_between_a_call_and_its_result() {
    let request = Content::approval_request("1", Content::function_call("1", "move", "{}"));
    let approval = request.to_approval_response(true).unwrap();
    for answer in [approval, Content::function_result("1", "done")] {
        let mut turn = asks(&["one"]);
        turn.input = vec![Message::tool(vec![answer])];
        assert_eq!(run(turn).await, []);
    }
}

/// A skill whose text cannot be read.
struct Broken(SkillFrontmatter);

impl Skill for Broken {
    fn frontmatter(&self) -> &SkillFrontmatter {
        &self.0
    }

    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>> {
        let error = Error::other(IoError::other("no"));
        Box::pin(std::future::ready(Err(error)))
    }
}

#[tokio::test]
async fn a_broken_skill_does_not_stop_the_run() {
    let broken = Broken(SkillFrontmatter::new("broken", "Broken.").unwrap());
    let skills: [Arc<dyn Skill>; 2] = [Arc::new(broken), Arc::new(skill("one", "1", "Text 1"))];
    let mut turn = asks(&["broken", "one"]);
    SkillsProvider::new(skills)
        .before_run(&mut turn)
        .await
        .unwrap();
    assert_eq!(loaded_skills(&messages_of(&turn)), ["one"]);
}

#[test]
fn only_a_good_load_counts_as_loaded() {
    let read = finished("1", "read_skill_resource", "text", Some("read"));
    let wrong_name = finished("2", "load_skill", "Error: Skill 'x' not found.", None);
    let mut failed = finished("3", "load_skill", "Error", Some("failed"));
    let mut result = FunctionResult::new("3", Vec::new());
    result.exception = Some("no".to_owned());
    failed[1].contents = vec![Content::from(result).with_property(SKILL_CONTEXT_NAME, "failed")];
    let good = finished("4", "load_skill", "text", Some("good"));
    // The provider uses the id of the good call again.
    let again = finished("4", "other", "text", Some("other"));
    let messages = [read, wrong_name, failed, good, again].concat();
    assert_eq!(loaded_skills(&messages), ["good"]);
}

/// The provider gave both calls the same id. The framework ids say which one loaded the skill.
#[test]
fn a_load_beside_a_call_with_the_same_id_counts() {
    let part = |id: &str, tool: &str, text: &str, skill: &str| {
        let [mut call, mut result] = finished("x", tool, text, Some(skill));
        call.contents[0].as_function_call_mut().unwrap().id = Some(id.to_owned());
        let body = result.contents[0].as_function_result_mut().unwrap();
        body.id = Some(id.to_owned());
        [call, result].map(|message| message.contents)
    };
    let [load, text] = part("1", "load_skill", "Text 1", "one");
    let [read, resource] = part("2", "read_skill_resource", "A file", "two");
    for calls in [[&load, &read], [&read, &load]] {
        let calls = calls.map(Clone::clone).concat();
        let messages = [
            Message::new(Role::ASSISTANT, calls),
            Message::tool([text.clone(), resource.clone()].concat()),
        ];
        assert_eq!(loaded_skills(&messages), ["one"]);
    }
}
