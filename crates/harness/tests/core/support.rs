//! Small parts for the tests of providers.

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{ContextProvider, Instructions, Session, Tool, ToolError, Turn};
use serde_json::Value;

/// What a provider adds to a run of this session.
pub async fn turn(provider: &dyn ContextProvider, session: &Session) -> Turn {
    let mut turn = Turn::default();
    turn.session = session.clone();
    provider.before_run(&mut turn).await.unwrap();
    turn
}

/// The names of the tools, in order.
pub fn names(turn: &Turn) -> Vec<&str> {
    turn.tools.iter().map(Tool::name).collect()
}

pub fn tool<'a>(turn: &'a Turn, name: &str) -> &'a Tool {
    let found = turn.tools.iter().find(|tool| tool.name() == name);
    found.unwrap_or_else(|| panic!("Tool '{name}' was not found."))
}

/// All instructions as one text.
pub fn instructions(turn: &Turn) -> String {
    let texts = turn.instructions.iter().map(|part| match part {
        Instructions::Text(text) => &**text,
        Instructions::Parts(_) => panic!("The instructions are not a text."),
    });
    texts.collect::<Vec<_>>().join("\n")
}

/// The texts of the messages that the providers added.
pub fn messages(turn: &Turn) -> Vec<String> {
    let lists = turn.context().iter().map(|(_, list)| list);
    lists.flatten().map(|message| message.text()).collect()
}

/// Calls a tool as a model does.
pub async fn try_call(turn: &Turn, name: &str, arguments: Value) -> Result<String, ToolError> {
    let arguments: JsonMap = serde_json::from_value(arguments).unwrap();
    let contents = tool(turn, name)
        .invoke(arguments, agent_framework_core::ToolContext::default())
        .await?;
    let texts: Vec<_> = contents.iter().filter_map(Content::as_text).collect();
    Ok(texts.concat())
}

pub async fn call(turn: &Turn, name: &str, arguments: Value) -> String {
    try_call(turn, name, arguments).await.unwrap()
}

/// Calls a tool that answers with JSON.
pub async fn call_json(turn: &Turn, name: &str, arguments: Value) -> Value {
    serde_json::from_str(&call(turn, name, arguments).await).unwrap()
}

/// The text of the error of a tool that failed.
pub fn failure<T>(result: Result<T, ToolError>) -> String {
    match result {
        Err(ToolError::Failed(error)) => error.to_string(),
        Err(other) => panic!("The tool ended in another way: {other:?}"),
        Ok(_) => panic!("The tool did not fail."),
    }
}
