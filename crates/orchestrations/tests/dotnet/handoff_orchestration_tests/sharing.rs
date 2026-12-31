//! What the next agent sees.

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_orchestrations::SharedToolCalls;
use agent_framework_testkit::{FakeClient, answer, say};

use crate::common::streamed;
use crate::handoff::{asks, hands, pair, received, run, team, texts, tools};

#[tokio::test]
async fn handoffs_one_transfer_handoff_target_does_not_receive_handoff_function_messages_async() {
    const QUESTION: &str = "What is the derivative of x^2?";
    const ANSWER: &str = "The derivative of x^2 is 2x.";
    for with_reasoning in [false, true] {
        let mut contents = vec![hands("nextAgent", "call1")];
        if with_reasoning {
            let thought = Content::reasoning("The next agent can answer this question.");
            contents.insert(0, thought);
        }
        let first = FakeClient::new([answer(contents)]);
        let next = FakeClient::new([say(ANSWER)]);
        let builder = team([("initialAgent", &first), ("nextAgent", &next)]);
        let events = run(&builder, QUESTION).await;
        assert_eq!(asks(&events), pair("nextAgent", ANSWER));
        let heard = received(&next, 0);
        assert_eq!(heard.len(), 1);
        assert_eq!(heard[0].role, Role::USER);
        assert_eq!(heard[0].contents, [Content::text(QUESTION)]);
    }
}

#[tokio::test]
async fn handoffs_two_transfers_handoff_targets_do_not_receive_handoff_function_messages_async() {
    let routes = |text: &str, target, id| {
        FakeClient::new([answer(vec![Content::text(text), hands(target, id)])])
    };
    let first = routes("Routing to second agent", "secondAgent", "call1");
    let second = routes("Routing to third agent", "thirdAgent", "call2");
    let third = FakeClient::new([say("Hello from agent3")]);
    let agents = [
        ("initialAgent", &first),
        ("secondAgent", &second),
        ("thirdAgent", &third),
    ];
    let events = run(&team(agents), "abc").await;
    assert_eq!(asks(&events), pair("thirdAgent", "Hello from agent3"));
    let one = "Routing to second agent";
    let heard = received(&second, 0);
    assert_eq!(texts(&heard), ["abc", one]);
    assert_eq!(tools(&heard).len(), 0);
    let heard = received(&third, 0);
    assert_eq!(texts(&heard), ["abc", one, "Routing to third agent"]);
    assert_eq!(tools(&heard).len(), 0);
}

/// A conversation in which a tool ran before the team got it.
fn earlier() -> Vec<Message> {
    let call = Content::function_call("toolcall1", "get_weather", "{}");
    vec![
        Message::user("What's the weather? Also help me with math."),
        Message::new(Role::ASSISTANT, vec![call]).with_author("initialAgent"),
        Message::tool(vec![Content::function_result("toolcall1", "sunny")]),
        Message::assistant("The weather is sunny.").with_author("initialAgent"),
    ]
}

/// What the second agent hears of this conversation and of the handoff.
async fn second_hears(shared: SharedToolCalls, input: Vec<Message>) -> Vec<Message> {
    let contents = vec![
        Content::text("Routing you now"),
        hands("nextAgent", "call1"),
    ];
    let first = FakeClient::new([answer(contents)]);
    let next = FakeClient::new([say("response")]);
    let builder = team([("initialAgent", &first), ("nextAgent", &next)]);
    let workflow = builder.shared_tool_calls(shared).build().unwrap();
    streamed(workflow.run(input)).await;
    received(&next, 0)
}

#[tokio::test]
async fn handoffs_filtering_none_handoff_target_receives_all_messages_including_tool_calls_async() {
    let input = vec![Message::user("hello")];
    let heard = second_hears(SharedToolCalls::All, input).await;
    assert_eq!(heard[0].text(), "hello");
    assert_eq!(tools(&heard), ["call:call1", "result:call1"]);
}

#[tokio::test]
async fn handoffs_filtering_all_handoff_target_does_not_receive_any_tool_calls_async() {
    let heard = second_hears(SharedToolCalls::None, earlier()).await;
    assert_eq!(tools(&heard).len(), 0);
    assert!(heard.iter().all(|one| one.role != Role::TOOL));
    let texts = texts(&heard);
    assert!(texts[0].contains("What's the weather"));
    assert_eq!(texts.last().unwrap(), "Routing you now");
}

#[tokio::test]
async fn handoffs_filtering_handoff_only_preserves_non_handoff_tool_calls_async() {
    let heard = second_hears(SharedToolCalls::WithoutHandoffs, earlier()).await;
    assert_eq!(tools(&heard), ["call:toolcall1", "result:toolcall1"]);
    assert_eq!(heard.last().unwrap().text(), "Routing you now");
}
