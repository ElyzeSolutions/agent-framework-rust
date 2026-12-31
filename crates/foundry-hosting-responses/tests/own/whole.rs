//! An agent that says everything at its end, without an update before.

use agent_framework_core::types::{AgentResponse, Message, Role};
use agent_framework_testkit::Act;
use serde_json::json;

use crate::support::approvals::{after, asks, decide, question};
use crate::support::{Caller, agent, host, text};

#[tokio::test]
async fn an_answer_without_updates_reaches_the_caller() {
    let asked = question("ask-1");
    let last = AgentResponse::new(vec![Message::new(Role::ASSISTANT, vec![asked.clone()])]);
    let last = Act::Say(Box::new(last));
    let mut said = AgentResponse::new(vec![Message::assistant("All of it.")]);
    let counts = json!({"input_token_count": 3, "output_token_count": 4});
    said.usage_details = Some(serde_json::from_value(counts).unwrap());
    for is_stream in [false, true] {
        let agent = agent(Act::Say(Box::new(said.clone())))
            .then(asks(vec![asked.clone()], last.clone()))
            .then(after(vec![text("Deleted.")]));
        let caller = Caller::local(host(&agent));
        let first = caller.say("Hello", is_stream).await;
        assert_eq!(first.text(), "All of it.");
        let usage = &first.answer()["usage"];
        assert_eq!(
            (&usage["input_tokens"], &usage["output_tokens"]),
            (&json!(3), &json!(4))
        );

        // A question goes the same way as in an update: the session knows it before the caller reads it.
        let second = caller.follow("Delete it", is_stream, &first).await;
        let yes = vec![decide(&second.question(), true)];
        let third = caller.reply_to(&second, yes, is_stream).await;
        assert_eq!(third.text(), "Deleted.");
    }
    let agent = agent(asks(vec![asked], last));
    let more = json!({"store": false});
    let reply = Caller::local(host(&agent))
        .say_with("Delete it", false, more)
        .await;
    reply.assert_wrong("requires store=true");
}
