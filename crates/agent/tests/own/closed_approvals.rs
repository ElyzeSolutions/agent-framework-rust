//! Which question a result closes, when the provider gave two calls the same id.

use agent_framework_agent::remove_finished_approvals;
use agent_framework_core::types::{Content, Message, Role};

/// The request for a call with this framework id. All calls have the same id of the provider.
fn request(id: &str) -> Content {
    let mut call = Content::function_call("x", "send", "{}");
    call.as_function_call_mut().unwrap().id = Some(id.to_owned());
    Content::approval_request(id, call)
}

fn result(id: &str) -> Message {
    let mut result = Content::function_result("x", "sent");
    result.as_function_result_mut().unwrap().id = Some(id.to_owned());
    Message::tool(vec![result])
}

/// The requests and decisions that stay.
fn left(messages: Vec<Message>) -> Vec<Content> {
    let messages = remove_finished_approvals(messages).into_iter();
    let mut contents: Vec<_> = messages.flat_map(|message| message.contents).collect();
    contents.retain(|content| content.as_function_result().is_none());
    contents
}

#[test]
fn a_result_closes_only_the_question_about_its_call() {
    let (first, second) = (request("1"), request("2"));
    let asked = Message::new(Role::ASSISTANT, vec![first.clone(), second.clone()]);
    let yes = |request: &Content| request.to_approval_response(true).unwrap();

    // The first question still waits for the person.
    let person = Message::new(Role::USER, vec![yes(&second)]);
    let messages = vec![asked.clone(), person, result("2")];
    assert_eq!(left(messages), std::slice::from_ref(&first));

    // The first tool still waits for its turn.
    let person = Message::new(Role::USER, vec![yes(&first), yes(&second)]);
    let messages = vec![asked.clone(), person, result("2")];
    assert_eq!(left(messages), [yes(&first)]);

    // This tool ran without a question.
    let messages = vec![asked, result("3")];
    assert_eq!(left(messages), [first, second]);
}
