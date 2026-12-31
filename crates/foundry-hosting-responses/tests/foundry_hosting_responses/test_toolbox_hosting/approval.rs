//! Tools of a toolbox that need a yes, and what the caller sees of their results.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::ContentKind;
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_mcp::ResultContent;
use agent_framework_testkit::{FakeClient, answer, say};
use serde_json::{Value, json};

use super::model::Model;
use super::servers::results;
use super::servers::{Guarded, LINK, TOOLS, assert_status, assert_waits, called, items, links};
use super::ways;
use crate::support::approvals::decide;
use crate::support::models::shared;
use crate::support::{Caller, call, host_of, user};
use crate::toolboxes::{Remote, ruled};

const SEARCH: &str = "learn___microsoft_docs_search";

/// A model that searches first and then says `done`.
fn searching() -> FakeClient {
    FakeClient::new([
        answer(vec![call("call-search", SEARCH, json!("{}"))]),
        say("done"),
    ])
}

#[tokio::test]
async fn test_structured_only_citations_reach_hosted_final_answer() {
    let citation = |start: u64| {
        json!({
            "type": "url_citation", "url": "https://example.test/source", "title": "Source",
            "start_index": start, "end_index": 4,
        })
    };
    let structured = json!({"summary": "Structured search result", "annotations": [citation(0)]});
    let prose = json!({
        "type": "text", "text": "Hidden search prose", "_meta": {"annotations": [citation(0)]},
    });
    let result = json!({"content": [prose], "structuredContent": structured});
    for is_stream in [false, true] {
        let remote = Remote::start().await;
        remote.set_tools([ruled(SEARCH, "never".into())]);
        let whole = result.clone();
        remote.answer("tools/call", move |request| request.result(whole.clone()));
        let toolbox = remote
            .builder()
            .server(|server| server.result_content(ResultContent::StructuredOnly));
        let client = searching();
        let agent = ChatAgent::builder(client.clone()).tool_source(toolbox.build().unwrap());
        let caller = Caller::local(host_of(shared(agent.build().unwrap())));
        let more = json!({"store": false});
        let reply = caller.say_with("Search", is_stream, more).await;
        let part = reply.part("done");
        assert_eq!(part["annotations"], json!([citation(4)]));
        if is_stream {
            let events = reply.events_of("response.output_text.annotation.added");
            let added: Vec<&Value> = events.iter().map(|event| &event["annotation"]).collect();
            assert_eq!(added, [&citation(4)]);
        }
        let requests = client.requests();
        let contents = requests[1].messages.visible().flat_map(|it| &it.contents);
        let results: Vec<_> = contents
            .filter_map(|content| match &content.kind {
                ContentKind::FunctionResult(result) => Some(result),
                _ => None,
            })
            .collect();
        assert_eq!(results.len(), 1);
        let seen = json!(results[0])["result"].as_str().unwrap().to_owned();
        assert_eq!(serde_json::from_str::<Value>(&seen).unwrap(), structured);
        assert_eq!(called(&remote), [SEARCH]);
    }
}

#[tokio::test]
async fn test_responses_host_returns_metadata_approval_before_tool_execution() {
    for is_stream in [false, true] {
        let remote = Remote::start().await;
        remote.set_tools([ruled(SEARCH, "always".into())]);
        let agent = ChatAgent::builder(searching()).tool_source(remote.toolbox());
        let caller = Caller::local(host_of(shared(agent.build().unwrap())));
        let first = caller.say("Search the docs", is_stream).await;
        first.complete();
        let question = first.question();
        assert_eq!(results(&first), [""; 0]);
        assert_eq!(called(&remote), [""; 0]);
        let yes = vec![decide(&question, true)];
        let second = caller.reply_to(&first, yes, is_stream).await;
        second.complete();
        assert_eq!(results(&second).len(), 1);
        assert_eq!(called(&remote), [SEARCH]);
    }
}

#[tokio::test]
async fn test_toolbox_oauth_consent_remains_distinct_from_native_policy_approval() {
    for (is_stream, history) in ways() {
        let toolbox = Guarded::start().await;
        toolbox.rule(&TOOLS, "always");
        let model = Model::new(&TOOLS);
        let (caller, sessions) = toolbox.caller(&model, history);
        let first = caller.say("Run the tools", is_stream).await;
        let questions = first.questions();
        assert_eq!(questions.len(), 3);
        assert_eq!(toolbox.calls(), [""; 0]);
        assert_eq!(links(&first), [""; 0]);

        // An answer with new input changes nothing.
        let decisions: Vec<Value> = questions.iter().map(|id| decide(id, true)).collect();
        let before = json!(sessions.get(&first.id()).unwrap());
        let text = json!([{"type": "input_text", "text": "Keep this instruction."}]);
        let mut mixed = vec![user(text)];
        mixed.extend(decisions.clone());
        let refused = caller.reply_to(&first, mixed, is_stream).await;
        refused.assert_wrong("cannot be mixed with new input");
        assert_eq!(json!(sessions.get(&first.id()).unwrap()), before);
        assert_eq!(toolbox.calls(), [""; 0]);

        let second = caller.reply_to(&first, decisions, is_stream).await;
        assert_status(&second, "incomplete");
        assert_eq!(links(&second), [LINK]);
        assert_waits(&results(&second));
        assert_eq!(toolbox.calls(), TOOLS);
        model.assert_clean();
        let saved = sessions.get(&second.id()).unwrap();
        if history == HistorySource::InferenceService {
            assert_eq!(saved.service_id(), Some("resp_model_2".into()));
            let requests = model.requests();
            assert_eq!(requests.len(), 2);
            let input = requests[1]["input"].as_array().unwrap();
            assert_eq!(crate::support::types(input), ["function_call_output"; 3]);
        }
        assert_eq!(items(&second, "mcp_approval_request"), [Value::Null; 0]);
    }
}
