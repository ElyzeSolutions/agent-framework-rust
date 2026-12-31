//! Updates of several agents as one answer.

use agent_framework_core::types::{AgentResponseUpdate, Content, Role};
use agent_framework_workflows::WorkflowAgent;

/// Some services count their calls from one in each answer. So two agents have a call with the same id.
#[test]
fn a_result_goes_to_the_answer_of_its_own_call() {
    let update = |response: Option<&str>, message: &str, content: Content| AgentResponseUpdate {
        role: Some(if response.is_some() {
            Role::ASSISTANT
        } else {
            Role::TOOL
        }),
        response_id: response.map(str::to_owned),
        message_id: Some(message.to_owned()),
        ..AgentResponseUpdate::new(vec![content])
    };
    let call = |id: &str| {
        let mut call = Content::function_call("call_1", "look", "{}");
        call.as_function_call_mut().unwrap().id = Some(id.to_owned());
        call
    };
    let result = |id: &str| {
        let mut result = Content::function_result("call_1", id);
        result.as_function_result_mut().unwrap().id = Some(id.to_owned());
        result
    };
    let updates = vec![
        update(Some("one"), "m1", call("a")),
        update(Some("two"), "m2", call("b")),
        update(None, "m3", result("a")),
        update(None, "m4", result("b")),
    ];
    let answer = WorkflowAgent::merge_updates(updates, "all").unwrap();
    let contents = answer.messages.iter().flat_map(|one| &one.contents);
    let ids: Vec<_> = contents
        .map(|content| {
            let call = content.as_function_call().map(|call| &call.id);
            let result = content.as_function_result().map(|result| &result.id);
            call.or(result).unwrap().clone().unwrap()
        })
        .collect();
    assert_eq!(ids, ["a", "a", "b", "b"]);
}
