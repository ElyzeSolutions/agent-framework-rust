//! `HandoffMessageFilterTests.cs`, through a whole team.

use agent_framework_core::types::{Content, Message};
use agent_framework_orchestrations::{HandoffBuilder, SharedToolCalls};
use agent_framework_testkit::{FakeClient, Reply, answer, say, tool};

use crate::handoff::{agent, built, hands, received, run, team, texts, tools};

/// Two agents use a tool and give the conversation away. A service can use one id again after its result.
async fn third_hears(shared: SharedToolCalls, ids: [&str; 4]) -> Vec<Message> {
    let [first_tool, first_handoff, second_tool, second_handoff] = ids;
    let client = |tool: &str, text: &str, target: &str, handoff: &str| {
        let call = Content::function_call(tool, "lookup", "{}");
        let last = answer(vec![Content::text(text), hands(target, handoff)]);
        FakeClient::new([Reply::from(answer(vec![call])), last.into()])
    };
    let first = client(first_tool, "one", "second", first_handoff);
    let second = client(second_tool, "two", "third", second_handoff);
    let third = FakeClient::new([say("three")]);
    let with_tool = |client: &FakeClient, name: &str| {
        let lookup = tool("lookup", &[], |_| "found".to_owned());
        built(client, name).tools([lookup]).build().unwrap()
    };
    let agents = [
        with_tool(&first, "first"),
        with_tool(&second, "second"),
        agent(&third, "third"),
    ];
    let builder = HandoffBuilder::new(&agents).start_agent(&agents[0]);
    run(&builder.shared_tool_calls(shared), "go").await;
    let heard = received(&third, 0);
    assert_eq!(texts(&heard).concat(), "goonetwo");
    heard
}

#[tokio::test]
async fn test_handoff_message_filter_filters_only_expected_messages() {
    for ids in [
        ["a", "b", "c", "d"],
        ["a", "b", "a", "b"],
        ["a", "a", "a", "a"],
    ] {
        let [one, two, three, four] = ids;
        let heard = third_hears(SharedToolCalls::None, ids).await;
        assert_eq!(tools(&heard).len(), 0);
        let pairs = |ids: &[&str]| -> Vec<String> {
            let pairs = ids
                .iter()
                .flat_map(|id| [format!("call:{id}"), format!("result:{id}")]);
            pairs.collect()
        };
        let heard = third_hears(SharedToolCalls::WithoutHandoffs, ids).await;
        assert_eq!(tools(&heard), pairs(&[one, three]));
        let heard = third_hears(SharedToolCalls::All, ids).await;
        assert_eq!(tools(&heard), pairs(&[one, two, three, four]));
    }
}

#[tokio::test]
async fn test_handoff_message_filter_drops_reasoning_only_handoff_messages() {
    for shared in [SharedToolCalls::WithoutHandoffs, SharedToolCalls::None] {
        for with_reasoning in [false, true] {
            let mut contents = vec![hands("orders", "call1")];
            if with_reasoning {
                contents.insert(
                    0,
                    Content::reasoning("The orders specialist should answer."),
                );
            }
            let triage = FakeClient::new([answer(contents)]);
            let orders = FakeClient::new([say("It is on its way.")]);
            let builder = team([("triage", &triage), ("orders", &orders)]);
            run(
                &builder.shared_tool_calls(shared),
                "What is the status of my order?",
            )
            .await;
            let heard = received(&orders, 0);
            assert_eq!(heard.len(), 1);
            assert_eq!(heard[0].text(), "What is the status of my order?");
        }
    }
}
