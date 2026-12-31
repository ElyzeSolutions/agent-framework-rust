//! What an entity sees of a run: whether a tool started, and which messages the service took.

use agent_framework_core::types::{ChatResponse, Content, Error, ErrorKind, FunctionCall};
use agent_framework_testkit::{FakeClient, Reply, answer, results, say, tool};

use crate::service::{builder, durable, host, request, storing, taken, turns};

pub fn call_lookup(conversation: Option<&str>) -> ChatResponse {
    let call = FunctionCall::new("call-1", "lookup", r#"{"key":"durable"}"#);
    let mut answer = answer(vec![Content::from(call)]);
    answer.conversation_id = conversation.map(str::to_owned);
    answer
}

pub fn failure(text: &str) -> Reply {
    Reply::Broken(Vec::new(), Error::new(ErrorKind::ChatClient, text))
}

#[tokio::test]
async fn test_durable_tool_guard_reaches_delegated_core_invocation_without_mutating_configuration()
{
    for is_enabled in [false, true] {
        let lookup = tool("lookup", &["key"], |values| {
            format!("value:{}", values["key"].as_str().unwrap())
        });
        // This model calls a tool also when it must not.
        let rule = |request: &agent_framework_core::ChatRequest| {
            let messages: Vec<_> = request.messages.visible().cloned().collect();
            if results(&messages).is_empty() {
                call_lookup(None)
            } else {
                say("answer-2")
            }
        };
        let client = FakeClient::new(std::iter::repeat_n(Reply::decide(rule), 3));
        let client = client
            .with_final(Reply::decide(rule))
            .with_final(Reply::decide(rule));
        let mut host = host(durable(builder(&client).tools(vec![lookup.clone()])));
        let mut request = request("first", &["B"]);
        request["enable_tool_calls"] = is_enabled.into();
        let answer = host.run(request).await;
        assert_eq!(lookup.call_count(), u32::from(is_enabled));
        if is_enabled {
            assert_eq!(answer.text(), "answer-2");
            let requests = client.requests();
            let last: Vec<_> = requests[1].messages.visible().cloned().collect();
            assert_eq!(results(&last), [("call-1", "value:durable")]);
        }
    }
}

#[tokio::test]
async fn test_service_acceptance_does_not_observe_a_failed_first_service_call() {
    let client = storing(FakeClient::new([failure("service parent is not visible")]));
    let mut host = host(durable(builder(&client)));
    let answer = host.run(request("first", &["B"])).await;
    assert!(answer.text().contains("service parent is not visible"));
    assert_eq!(taken(&host).len(), 0);
}

#[tokio::test]
async fn test_service_acceptance_retains_completed_leaf_before_later_service_failure() {
    let lookup = tool("lookup", &["key"], |_| "found".to_owned());
    let client = storing(FakeClient::new([
        Reply::from(call_lookup(Some("S1"))),
        failure("service parent is not visible"),
    ]));
    let mut host = host(durable(builder(&client).tools(vec![lookup])));
    let mut request = request("first", &["B"]);
    request["enable_tool_calls"] = true.into();
    let answer = host.run(request).await;
    assert!(answer.text().contains("service parent is not visible"));
    assert_eq!(turns(&client), 2);
    assert_eq!(taken(&host), ["occ-B"]);
}
