//! The caller sees only what is for the caller.

use agent_framework_core::Session;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, FunctionCall, FunctionResult, Message, Role,
};
use agent_framework_workflows::{Context, Executor, WorkflowBuilder};

use super::super::{agent, live, texts, turn, update_texts, whole, yielding};

fn by(role: Role, text: &str) -> Message {
    Message::new(role, vec![Content::text(text)])
}

fn weather(call_id: &str) -> Content {
    FunctionCall::new(call_id, "get_weather", r#"{"city": "Paris"}"#).into()
}

fn measured(call_id: &str, text: &str) -> Message {
    let result = FunctionResult::new(call_id, vec![Content::text(text)]);
    Message::tool(vec![result.into()])
}

/// The authors and texts of the messages.
fn authors(messages: &[Message]) -> Vec<(String, String)> {
    let messages = messages.iter();
    messages
        .map(|one| (one.author_name.clone().unwrap_or_default(), one.text()))
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    crate::agents::said(expected)
}

#[tokio::test]
async fn test_workflow_as_agent_filters_non_assistant_messages_from_agent_response() {
    let sent = AgentResponse::new(vec![
        Message::system("System instructions"),
        Message::user("User input question"),
        Message::assistant("Assistant answer").with_author("Teacher"),
        by(Role::TOOL, "Tool execution result"),
    ]);
    let agent = agent(&yielding(vec![sent]));
    let expected = pairs(&[("Teacher", "Assistant answer")]);
    let (updates, joined) = live(&agent, "hello").await;
    assert_eq!(updates.len(), 1);
    assert_eq!(authors(&joined.messages), expected);
    let answer = whole(&agent, "hello").await;
    assert_eq!(answer.messages[0].role, Role::ASSISTANT);
    assert_eq!(authors(&answer.messages), expected);
}

#[tokio::test]
async fn test_workflow_as_agent_filters_non_assistant_messages_from_list_of_messages() {
    let sent = vec![
        Message::user("what is 2+2?"),
        Message::assistant("4").with_author("Maths"),
        Message::system("system prompt"),
        Message::assistant("four").with_author("English"),
    ];
    let agent = agent(&yielding(vec![sent]));
    let expected = pairs(&[("Maths", "4"), ("English", "four")]);
    let (updates, joined) = live(&agent, "calc").await;
    assert_eq!(updates.len(), 2);
    let is_answer = |update: &AgentResponseUpdate| update.role == Some(Role::ASSISTANT);
    assert!(updates.iter().all(is_answer));
    assert_eq!(authors(&joined.messages), expected);
    let answer = whole(&agent, "calc").await;
    assert_eq!(authors(&answer.messages), expected);
}

#[tokio::test]
async fn test_workflow_as_agent_drops_orphaned_function_calls() {
    let sent = vec![
        Message::new(Role::ASSISTANT, vec![weather("call-1")]),
        measured("call-1", "18C"),
        Message::assistant("It is 18C in Paris."),
    ];
    let answer = whole(&agent(&yielding(vec![sent])), "weather").await;
    assert_eq!(answer.messages, [Message::assistant("It is 18C in Paris.")]);
}

#[tokio::test]
async fn test_workflow_as_agent_drops_reasoning_call_group_atomically() {
    let thought = Content::text("The user wants the weather, I should call the tool.");
    let sent = vec![
        Message::new(Role::ASSISTANT, vec![thought, weather("call-2")]),
        measured("call-2", "21C"),
        Message::assistant("It is 21C in Rome."),
    ];
    let agent = agent(&yielding(vec![sent]));
    let (updates, _) = live(&agent, "weather").await;
    assert_eq!(update_texts(&updates), ["It is 21C in Rome."]);
    let answer = whole(&agent, "weather").await;
    assert_eq!(texts(&answer.messages), ["It is 21C in Rome."]);
}

/// The texts that come through for these updates.
async fn shown(sent: Vec<AgentResponseUpdate>) -> Vec<String> {
    let (updates, _) = live(&agent(&yielding(sent)), "test").await;
    let is_answer = |update: &AgentResponseUpdate| update.role == Some(Role::ASSISTANT);
    assert!(updates.iter().all(is_answer));
    update_texts(&updates)
}

fn part(text: &str, role: Option<Role>) -> AgentResponseUpdate {
    AgentResponseUpdate {
        role,
        ..AgentResponseUpdate::text_part(text)
    }
}

#[tokio::test]
async fn test_workflow_as_agent_stream_drops_function_call_updates() {
    let call = AgentResponseUpdate {
        role: Some(Role::ASSISTANT),
        ..AgentResponseUpdate::new(vec![weather("call-3")])
    };
    let answer = part("It is 3C in Oslo.", Some(Role::ASSISTANT));
    assert_eq!(shown(vec![call, answer]).await, ["It is 3C in Oslo."]);
}

#[tokio::test]
async fn test_workflow_as_agent_stream_roleless_user_continuation_not_leaked() {
    let sent = vec![
        part("user said: hello", Some(Role::USER)),
        part(" and this too", None),
        part("the answer", Some(Role::ASSISTANT)),
    ];
    assert_eq!(shown(sent).await, ["the answer"]);
}

#[tokio::test]
async fn test_workflow_as_agent_filters_single_non_assistant_message() {
    let agent = agent(&yielding(vec![Message::user("echoed user message")]));
    assert_eq!(live(&agent, "test").await.0, []);
    assert_eq!(whole(&agent, "test").await.messages, []);
}

#[tokio::test]
async fn test_workflow_as_agent_filters_user_agent_response_update() {
    let sent = vec![
        part("echo", Some(Role::USER)),
        part("answer", Some(Role::ASSISTANT)),
    ];
    assert_eq!(shown(sent).await, ["answer"]);
}

#[tokio::test]
async fn test_workflow_as_agent_empty_after_filtering() {
    let sent = AgentResponse::new(vec![
        Message::user("user msg"),
        Message::system("system msg"),
        by(Role::TOOL, "tool msg"),
    ]);
    let answer = whole(&agent(&yielding(vec![sent])), "test").await;
    assert_eq!(answer.messages, []);
    assert!(answer.raw.is_empty());
}

#[tokio::test]
async fn test_workflow_as_agent_multi_turn_user_input_not_compounded() {
    let handler = |messages: Vec<Message>, ctx: Context<(), AgentResponse>| async move {
        let question = messages.last().unwrap().text();
        let answer = format!("Answer: {question}");
        ctx.output(AgentResponse::new(vec![
            Message::user(question),
            Message::assistant(answer),
        ]));
        Ok(())
    };
    let executor = Executor::function("history-exec", handler).unwrap();
    let agent = agent(&WorkflowBuilder::new(&executor).build().unwrap());
    for is_live in [false, true] {
        let session = Session::new();
        for input in ["first_query", "second_query"] {
            let answer = turn(&agent, input, &session, is_live).await;
            assert_eq!(answer.messages.len(), 1);
            assert_eq!(answer.text(), format!("Answer: {input}"));
        }
    }
}
