//! One answer of the model with a finished call, a call that needs a consent, and a call that waits for the person.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ApprovalRequest, Content, JsonMap};
use agent_framework_core::{MiddlewareSet, Tool, ToolCall, ToolError, from_fn};
use agent_framework_foundry_hosting_responses::HistorySource;
use serde_json::{Value, json};

use super::model::Model;
use super::servers::{
    COMPLETED, Guarded, LINK, PROTECTED, assert_status, call_ids, items, links, results,
};
use super::ways;
use crate::support::approvals::{decide, result};
use crate::support::models::kept;
use crate::support::{Caller, content, of_type, parse};

/// The tool that waits for a person.
const AWAITING: &str = "awaiting_input";

/// Why a call waits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Waits {
    /// The tool asks the person for a text.
    ForInput,
    /// A middleware asks for a yes.
    ForApproval,
}

/// The tool [`AWAITING`], and how often it ran.
fn awaiting(waits: Waits, needs_approval: bool) -> (Tool, Arc<AtomicUsize>) {
    let runs = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&runs);
    let run = move |_: JsonMap, _| {
        counter.fetch_add(1, Ordering::SeqCst);
        std::future::ready(match waits {
            Waits::ForApproval => Ok("pending-result".to_owned()),
            Waits::ForInput => Err(ToolError::NeedsInput(vec![
                asked("Please supply the missing input."),
                asked("Return the input as this call's result."),
            ])),
        })
    };
    let schema = json!({"type": "object", "properties": {}});
    let tool = Tool::with_schema(AWAITING, "", schema, run);
    let tool = if needs_approval {
        tool.needs_approval()
    } else {
        tool
    };
    (tool, runs)
}

fn asked(text: &str) -> Content {
    content(json!({"type": "text", "text": text, "user_input_request": true}))
}

/// Asks for one more yes before the tool [`AWAITING`] runs, also when the call has the yes of its rule.
fn second_question() -> MiddlewareSet {
    MiddlewareSet::new().with_tool(from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            let has_answer = call
                .request_id()
                .is_some_and(|id| id.starts_with("runtime-"));
            if call.tool().name() != AWAITING || has_answer {
                return next.run(call).await;
            }
            let id = format!("runtime-{}", call.context.call_id);
            let mut own =
                Content::function_call(&call.context.call_id, AWAITING, call.arguments.clone());
            if let Some(own) = own.as_function_call_mut()
                && !call.context.id.is_empty()
            {
                own.id = Some(call.context.id.clone());
            }
            let request = Content::from(ApprovalRequest {
                id: id.clone(),
                function_call: Box::new(own),
            });
            let request = request
                .with_property("_approval_request_id", id)
                .with_property("_replacement_approval_request", true);
            call.output = Some(vec![request]);
            Ok(())
        })
    }))
}

/// The id of the call and the text of each result.
fn by_call(items: &[Value]) -> BTreeMap<String, String> {
    let pairs = items.iter().map(|item| {
        let text = |name: &str| item[name].as_str().unwrap().to_owned();
        (text("call_id"), text("output"))
    });
    pairs.collect()
}

async fn assert_keeps(is_stream: bool, history: HistorySource, waits: Waits, is_approved: bool) {
    let toolbox = Guarded::start().await;
    let rule = if is_approved { "always" } else { "never" };
    toolbox.rule(&[COMPLETED, PROTECTED], rule);
    let (tool, runs) = awaiting(waits, is_approved);
    let ran = || runs.load(Ordering::SeqCst);
    let is_input = waits == Waits::ForInput;
    let names = match waits {
        Waits::ForInput => [COMPLETED, PROTECTED, AWAITING],
        Waits::ForApproval => [AWAITING, COMPLETED, PROTECTED],
    };
    let model = Model::new(&names);
    let mut agent = ChatAgent::builder(model.client())
        .tool_source(toolbox.remote.toolbox())
        .tools(tool);
    if !is_input {
        agent = agent.middleware(second_question());
    }
    let (host, sessions) = kept(agent.build().unwrap(), history);
    let caller = Caller::local(if is_input { parse(host) } else { host });
    let mut calls = [COMPLETED, PROTECTED].map(str::to_owned).to_vec();
    calls.sort();
    let called = || {
        let mut calls = toolbox.calls();
        calls.sort();
        calls
    };

    let mut first = caller.say("Run the tools", is_stream).await;
    if is_approved {
        let questions = first.questions();
        assert_eq!(questions.len(), 3);
        assert_eq!((toolbox.calls().len(), ran()), (0, 0));
        let yes = questions.iter().map(|id| decide(id, true)).collect();
        first = caller.reply_to(&first, yes, is_stream).await;
    }
    assert_status(&first, "incomplete");
    assert_eq!(links(&first), [LINK]);
    let ids = ["call_initial_0", "call_initial_1", "call_initial_2"];
    let open = ids[names.iter().position(|name| *name == AWAITING).unwrap()];
    let done = items(&first, "function_call_output");
    let others: Vec<&str> = ids.into_iter().filter(|id| *id != open).collect();
    assert_eq!(call_ids(&done), others);
    let texts = results(&first);
    assert_eq!(texts[0], "search-result");
    assert!(texts[1].contains("OAuth consent is required"), "{texts:?}");
    assert_eq!(called(), calls);
    assert_eq!(model.requests().len(), 1);
    assert_eq!(ran(), usize::from(is_input));
    let (decision, output) = if is_input {
        assert!(first.body.contains("Please supply the missing input."));
        (result(open, "provided-input"), "provided-input")
    } else {
        (decide(&first.question(), true), "pending-result")
    };

    // The session survives a copy through its JSON form.
    let saved = sessions.get(&first.id()).unwrap();
    sessions.put(&first.id(), &saved);
    let second = caller.reply_to(&first, vec![decision], is_stream).await;
    second.complete();
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    let input = requests[1]["input"].as_array().unwrap();
    let outputs = of_type(input, "function_call_output");
    assert_eq!(outputs.len(), 3);
    if history == HistorySource::InferenceService {
        assert_eq!(call_ids(&outputs), ids);
    }
    let mut expected = by_call(&done);
    expected.insert(open.to_owned(), output.to_owned());
    assert_eq!(by_call(&outputs), expected);
    model.assert_clean();
    assert_eq!(ran(), 1);
    assert_eq!(links(&second), [""; 0]);

    let third = caller.follow("Continue.", is_stream, &second).await;
    third.complete();
    let requests = model.requests();
    assert_eq!(requests.len(), 3);
    if history == HistorySource::InferenceService {
        let input = requests[2]["input"].as_array().unwrap();
        assert_eq!(of_type(input, "function_call_output"), [Value::Null; 0]);
    }
    assert_eq!(called(), calls);
    assert_eq!(ran(), 1);
    model.assert_clean();
}

#[tokio::test]
async fn test_toolbox_oauth_consent_preserves_a_mixed_pending_batch() {
    for (is_stream, history) in ways() {
        for waits in [Waits::ForInput, Waits::ForApproval] {
            for is_approved in [false, true] {
                assert_keeps(is_stream, history, waits, is_approved).await;
            }
        }
    }
}
