//! Keeps what middleware changed in the options of a request, for the later requests of the run.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatOptions, LiveTools, Tool};

use crate::LOCAL_HISTORY_CONVERSATION;

/// Puts the changes between `given` and `now` into the options and the tools of the run.
///
/// The loop has options of its own in a request, for example no tools in the last one. They are in `given` too, so they stay a matter
/// of this request.
///
/// # Errors
///
/// Middleware added a tool with the name of another one.
pub(super) fn keep_changes(
    run: &mut ChatOptions,
    tools: &LiveTools,
    given: ChatOptions,
    now: ChatOptions,
) -> Result<()> {
    macro_rules! keep {
        ($($name:ident)*; $($map:ident)*) => {{
            // Without `..`, so that nobody forgets a new field.
            let ChatOptions { $($name,)* $($map,)* tools: given_tools, conversation_id } = given;
            $(if now.$name != $name {
                run.$name = now.$name;
            })*
            $(keep_map(&mut run.$map, &$map, now.$map);)*
            (given_tools, conversation_id)
        }};
    }
    let (given_tools, conversation) = keep!(
        model instructions tool_choice allow_multiple_tool_calls response_format temperature top_p max_tokens stop seed logit_bias
        frequency_penalty presence_penalty user store continuation_token;
        metadata extra additional_properties
    );
    // A history that saves after each call takes the mark of the loop away. The run still needs it.
    let is_mark = conversation.as_deref() == Some(LOCAL_HISTORY_CONVERSATION);
    if now.conversation_id != conversation && !(is_mark && now.conversation_id.is_none()) {
        run.conversation_id = now.conversation_id;
    }
    keep_tools(tools, &given_tools, &now.tools)
}

/// Key by key, because the loop can have changed another key for this request.
fn keep_map(run: &mut JsonMap, given: &JsonMap, now: JsonMap) {
    for name in given.keys().filter(|name| !now.contains_key(*name)) {
        run.remove(name);
    }
    for (name, value) in now {
        if given.get(&name) != Some(&value) {
            run.insert(name, value);
        }
    }
}

fn keep_tools(tools: &LiveTools, given: &[Tool], now: &[Tool]) -> Result<()> {
    let has = |list: &[Tool], tool: &Tool| list.iter().any(|one| one.is_same(tool));
    let is_equal =
        given.len() == now.len() && given.iter().zip(now).all(|(one, other)| one.is_same(other));
    if is_equal {
        return Ok(());
    }
    let gone = given.iter().filter(|tool| !has(now, tool));
    let gone: Vec<&str> = gone.map(Tool::name).collect();
    tools.remove(&gone);
    // Tools of the service have no name, so all of them went with one of them.
    let is_missing = |tool: &&Tool| !has(given, tool) || gone.contains(&tool.name());
    let new: Vec<Tool> = now.iter().filter(is_missing).cloned().collect();
    tools.add(&new)
}
