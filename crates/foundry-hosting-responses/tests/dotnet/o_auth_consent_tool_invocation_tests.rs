//! `OAuthConsentToolInvocationTests.cs`: a tool needs a consent while the agent works.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{ChatResponse, Content, JsonMap, Message};
use agent_framework_core::{CallPurpose, ClientInfo, Tool, ToolError};
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_testkit::{FakeClient, answer, broken_pair, results, say, tool};
use serde_json::{Value, json};
use tokio::sync::Barrier;

use crate::boxes::{calling, host_with};
use crate::support::approvals::{TALK, decide};
use crate::support::models::kept;
use crate::support::{CONSENT_LINK, Caller, Reader, Reply, call, content, of_type, text};
use crate::toolboxes::{CALL_ID, LINK, NEEDS_CONSENT, Remote, consent, failure, ruled};

const OTHER_LINK: &str = "https://other.consent.azure-apihub.net/auth?state=other";
const PROMPT: &str = "Find the synthetic record.";

/// Whether the person gave the consent. A clone is the same.
#[derive(Clone, Default)]
struct Consent(Arc<AtomicBool>);

impl Consent {
    fn give(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    fn is_given(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// A tool that works only after the consent.
    fn tool(&self, name: &str, link: &'static str) -> Tool {
        self.meeting(name, link, &Arc::new(Barrier::new(1)))
    }

    /// The same, but its calls also wait for other ones.
    fn meeting(&self, name: &str, link: &'static str, others: &Arc<Barrier>) -> Tool {
        let (consent, others) = (self.clone(), Arc::clone(others));
        let schema = json!({"type": "object"});
        Tool::with_schema(name, "", schema, move |_: JsonMap, _| {
            let (consent, others) = (consent.clone(), Arc::clone(&others));
            async move {
                others.wait().await;
                if consent.is_given() {
                    return Ok("protected result".to_owned());
                }
                Err(ToolError::NeedsInput(vec![content(json!({
                    "type": "oauth_consent_request", "consent_link": link, "user_input_request": true,
                    "additional_properties": {"server_label": "Foundry Toolbox"},
                }))]))
            }
        })
    }
}

/// The model calls these tools without arguments: the id of each call and the name.
fn calls(calls: &[(&str, &str)]) -> ChatResponse {
    let calls = calls.iter();
    answer(calls.map(|(id, name)| call(id, name, json!({}))).collect())
}

fn talks(agent: ChatAgentBuilder) -> Caller {
    Caller::local(kept(agent.build().unwrap(), HistorySource::Host).0)
}

async fn say_in(caller: &Caller, text: &str) -> Reply {
    let more = json!({"conversation": TALK});
    caller.say_with(text, true, more).await
}

/// The text of the result of each call in an answer. Each call must have one.
fn paired(answer: &Value) -> BTreeMap<String, String> {
    let output = answer["output"].as_array().unwrap();
    let id = |item: &Value| item["call_id"].as_str().unwrap().to_owned();
    let made = of_type(output, "function_call_output");
    let made: Vec<_> = made
        .iter()
        .map(|item| (id(item), item["output"].to_string()))
        .collect();
    let count = made.len();
    let made: BTreeMap<_, _> = made.into_iter().collect();
    assert_eq!(made.len(), count, "{answer}");
    let asked = of_type(output, "function_call");
    let mut asked: Vec<_> = asked.iter().map(id).collect();
    asked.sort();
    assert!(asked.iter().eq(made.keys()), "{answer}");
    made
}

/// The pages of the consents that an answer waits for.
fn links(answer: &Value) -> Vec<String> {
    assert_eq!(answer["status"], "incomplete", "{answer}");
    let output = answer["output"].as_array().unwrap();
    let asked = of_type(output, "oauth_consent_request").into_iter();
    asked
        .map(|item| item["consent_link"].as_str().unwrap().to_owned())
        .collect()
}

/// The result of a call that waits for the consent. The model must not see the page.
fn assert_interrupted(result: &str) {
    assert!(result.contains("OAuth consent"), "{result}");
    assert!(!result.contains("https://"), "{result}");
    assert!(!result.contains("protected result"), "{result}");
}

/// Each call in each request to the model has its result.
///
/// The history of the host has one message for each item, so the calls of one answer come as messages in a row. They count as one
/// here. A client does not send the request for a consent to its service.
fn assert_whole(client: &FakeClient) {
    for request in client.requests() {
        let mut whole: Vec<Message> = Vec::new();
        for message in request.messages.visible() {
            let mut message = message.clone();
            let is_consent = |it: &Content| it.type_name() == "oauth_consent_request";
            message.contents.retain(|content| !is_consent(content));
            if message.contents.is_empty() {
                continue;
            }
            match whole.last_mut() {
                Some(last) if last.role == message.role => last.contents.extend(message.contents),
                _ => whole.push(message),
            }
        }
        assert_eq!(broken_pair(&whole), None);
    }
}

/// The items of the last event are the same as the ones that the caller got one by one.
fn assert_same_items(reply: &Reply) {
    let done = reply.events_of("response.output_item.done").into_iter();
    let done: Vec<_> = done.map(|event| event["item"]["id"].clone()).collect();
    let output = reply.answer()["output"].clone();
    let last = output.as_array().unwrap().iter();
    let last: Vec<_> = last.map(|item| item["id"].clone()).collect();
    assert_eq!(done, last);
    assert!(last.iter().all(Value::is_string));
}

/// The server of a toolbox with a search, and with a tool that works only after the consent.
async fn peer(consent_given: &Consent) -> Remote {
    let remote = Remote::start().await;
    let given = consent_given.clone();
    remote.set_tools(["tool_search", "call_tool"].map(|name| ruled(name, "never".into())));
    remote.answer("tools/call", move |request| {
        let text = match request.body["params"]["name"].as_str().unwrap() {
            "tool_search" => "discovered",
            _ if given.is_given() => "protected result",
            _ => return request.error(NEEDS_CONSENT, &consent()),
        };
        request.result(json!({"content": [{"type": "text", "text": text}]}))
    });
    remote
}

async fn continues(consent_turns: usize, history: HistorySource) {
    let given = Consent::default();
    let remote = peer(&given).await;
    let ids = ["call_protected_1", "call_protected_2", "call_protected_3"];
    let mut replies = vec![calls(&[("call_search", "tool_search")])];
    let protected = ids.iter().take(consent_turns + 1);
    replies.extend(protected.map(|id| calls(&[(id, "call_tool")])));
    replies.push(say("Protected tool succeeded."));
    let client = FakeClient::new(replies);
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let caller = Caller::local(host_with(agent, [remote.toolbox()]).history(history));
    let caller = calling(&caller, "call-a");
    for turn in 0..consent_turns {
        let words = if turn == 0 { PROMPT } else { "I agreed." };
        let reply = say_in(&caller, words).await;
        let answer = reply.answer();
        assert_eq!(links(&answer), [LINK]);
        let results = paired(&answer);
        assert_interrupted(&results[ids[turn]]);
        if turn == 0 {
            assert!(results["call_search"].contains("discovered"));
        }
        assert_same_items(&reply);
    }
    given.give();
    let reply = say_in(&caller, "Now I agreed.").await;
    assert_eq!(reply.text(), "Protected tool succeeded.");
    let made = paired(&reply.complete());
    assert_eq!(made.len(), 1);
    assert!(made[ids[consent_turns]].contains("protected result"));
    assert_eq!(reply.output_of("oauth_consent_request").len(), 0);
    assert_same_items(&reply);

    assert_eq!(client.calls(), consent_turns + 3);
    assert_whole(&client);
    let last = client.requests().pop().unwrap();
    let last: Vec<_> = last.messages.visible().cloned().collect();
    assert!(results(&last).contains(&("call_search", "discovered")));
    let prompts = last.iter().filter(|message| message.text() == PROMPT);
    assert_eq!(prompts.count(), 1);
}

#[tokio::test]
async fn create_async_after_consent_continues_same_conversation_async() {
    for history in [HistorySource::Host, HistorySource::Agent] {
        for consent_turns in [1, 2] {
            continues(consent_turns, history).await;
        }
    }
}

/// In .NET a consent stops the calls after it when they run one by one. As in Python, here each call of the batch ends.
#[tokio::test]
async fn create_async_consent_during_tool_batch_preserves_completed_results_async() {
    for (is_parallel, is_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let given = Consent::default();
        let protected = given.tool("call_tool", CONSENT_LINK);
        let sibling = tool("completed_tool", &[], |_| "completed sibling".to_owned());
        let mut batch = [
            ("call_sibling", "completed_tool"),
            ("call_consent", "call_tool"),
        ];
        if is_first {
            batch.reverse();
        }
        let client = FakeClient::new([
            calls(&batch),
            calls(&[("call_retry", "call_tool")]),
            say("Protected tool succeeded."),
        ]);
        let agent = ChatAgent::builder(client.clone()).tools([sibling.clone(), protected.clone()]);
        let caller = talks(agent.tool_loop(move |config| config.is_parallel = is_parallel));

        let answer = say_in(&caller, PROMPT).await.answer();
        assert_eq!(links(&answer), [CONSENT_LINK]);
        let results = paired(&answer);
        assert!(results["call_sibling"].contains("completed sibling"));
        assert_interrupted(&results["call_consent"]);

        given.give();
        let reply = say_in(&caller, "I agreed.").await;
        let results = paired(&reply.complete());
        assert!(results["call_retry"].contains("protected result"));
        assert_eq!((sibling.call_count(), protected.call_count()), (1, 2));
        assert_eq!(client.calls(), 3);
        assert_whole(&client);
    }
}

/// The service keeps the conversation, so it gets the results before the answer ends. Else it would wait for them for ever.
#[tokio::test]
async fn create_async_consent_with_stored_output_enabled_reconciles_results_before_incomplete_async()
 {
    let kept_as = |answer: ChatResponse, id: &str| ChatResponse {
        conversation_id: Some(id.to_owned()),
        ..answer
    };
    let batch = calls(&[("call_consent", "call_tool"), ("call_other", "other_tool")]);
    let client = FakeClient::new([
        kept_as(batch, "resp_1"),
        kept_as(say("Authorization is required."), "resp_2"),
    ]);
    let client = client.with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    });
    let protected = Consent::default().tool("call_tool", CONSENT_LINK);
    let other = tool("other_tool", &[], |_| "other result".to_owned());
    let agent = ChatAgent::builder(client.clone()).tools([protected, other]);
    let (host, _) = kept(agent.build().unwrap(), HistorySource::Agent);

    let answer = say_in(&Caller::local(host), PROMPT).await.answer();
    assert_eq!(links(&answer), [CONSENT_LINK]);
    let shown = paired(&answer);
    assert_interrupted(&shown["call_consent"]);
    // As in Python, the caller does not get what the service says to the results. .NET shows it.
    assert!(of_type(answer["output"].as_array().unwrap(), "message").is_empty());

    assert_eq!(client.calls(), 2);
    let settled = client.requests().pop().unwrap();
    assert_eq!(settled.call.purpose, CallPurpose::Settlement);
    assert_eq!(settled.options.conversation_id.as_deref(), Some("resp_1"));
    let sent: Vec<_> = settled.messages.visible().cloned().collect();
    let sent: BTreeMap<_, _> = results(&sent).into_iter().collect();
    assert_interrupted(sent["call_consent"]);
    assert_eq!(sent["call_other"], "other result");
}

#[tokio::test]
async fn create_async_concurrent_consent_batch_emits_every_consent_requirement_async() {
    let (given, both) = (Consent::default(), Arc::new(Barrier::new(2)));
    let tools = [("first_tool", CONSENT_LINK), ("second_tool", OTHER_LINK)];
    let tools = tools.map(|(name, link)| given.meeting(name, link, &both));
    let batch = calls(&[("call_first", "first_tool"), ("call_second", "second_tool")]);
    let client = FakeClient::new([batch, say("unused")]);
    let caller = talks(ChatAgent::builder(client.clone()).tools(tools.clone()));
    let reply = say_in(&caller, PROMPT).await;
    let answer = reply.answer();
    assert_eq!(links(&answer), [CONSENT_LINK, OTHER_LINK]);
    for result in paired(&answer).values() {
        assert_interrupted(result);
    }
    assert_same_items(&reply);
    assert_eq!(tools.map(|tool| tool.call_count()), [1, 1]);
    assert_eq!(client.calls(), 1);
}

/// The yes was for one call. The call after the consent is a new one, so the person decides again.
#[tokio::test]
async fn create_async_consent_on_approved_tool_preserves_approval_requirement_async() {
    for approves in [false, true] {
        let given = Consent::default();
        let protected = given.tool("call_tool", CONSENT_LINK).needs_approval();
        let ids = ["call_approval_1", "call_approval_2"];
        let client = FakeClient::new(ids.map(|id| calls(&[(id, "call_tool")])));
        let caller = talks(ChatAgent::builder(client.clone()).tools(protected.clone()));
        let first = caller.say(PROMPT, true).await;
        first.complete();
        let question = first.question();
        assert_eq!(protected.call_count(), 0);

        let decision = vec![decide(&question, approves)];
        let second = caller.reply_to(&first, decision, true).await;
        if !approves {
            second.complete();
            assert_eq!(second.output_of("oauth_consent_request").len(), 0);
            assert_eq!(protected.call_count(), 0);
            continue;
        }
        let answer = second.answer();
        assert_eq!(links(&answer), [CONSENT_LINK]);
        assert_eq!((protected.call_count(), client.calls()), (1, 1));

        given.give();
        let third = caller.follow("I agreed.", true, &second).await;
        third.complete();
        assert_ne!(third.question(), question);
        assert_eq!((protected.call_count(), client.calls()), (1, 2));
        assert_whole(&client);
    }
}

#[tokio::test]
async fn create_async_tool_requires_consent_after_streaming_output_surfaces_consent_async() {
    for name in ["graph-retrieval___SearchInternalKnowledge", "call_tool"] {
        let remote = Remote::start().await;
        remote.set_tools([ruled(name, "never".into())]);
        remote.fail("tools/call", NEEDS_CONSENT, consent());
        let words = text("I look at the knowledge.");
        let client = FakeClient::new([answer(vec![words, call("call_1", name, json!({}))])]);
        let agent = ChatAgent::builder(client.clone()).build().unwrap();
        let caller = Caller::local(host_with(agent, [remote.toolbox()]));
        let reply = calling(&caller, "call-a").say(PROMPT, true).await;

        let item_of = |kind: &str| {
            let events = reply.events_of(kind).into_iter();
            let items: Vec<Value> = events.map(|event| event["item"].clone()).collect();
            let mut items = of_type(&items, "oauth_consent_request");
            assert_eq!(items.len(), 1);
            items.remove(0)
        };
        let added = item_of("response.output_item.added");
        assert_eq!(added["consent_link"], LINK);
        assert_eq!(added["server_label"], "send_email");
        assert_eq!(item_of("response.output_item.done")["id"], added["id"]);
        let answer = reply.answer();
        assert_eq!(links(&answer), [LINK]);
        assert_eq!(
            answer["output"][0]["content"][0]["text"],
            "I look at the knowledge."
        );
        assert_eq!(remote.http.calls("tools/call").len(), 1);
        assert_eq!(client.calls(), 1);
    }
}

/// Three callers wait at the same time. One goes away, and each of the others gets the page for its own account.
#[tokio::test]
async fn create_async_concurrent_consent_requests_keep_their_own_links_and_cancellation_async() {
    let link = |call_id: &str| format!("https://{call_id}.consent.azure-apihub.net/auth");
    let remote = Remote::start().await;
    remote.answer("tools/call", move |request| {
        let link = link(request.header(CALL_ID).unwrap());
        let text = failure(&[("mail", "CONSENT_REQUIRED", &link)]);
        request.error(NEEDS_CONSENT, &text)
    });
    let gate = remote.hold("tools/call");
    let client = FakeClient::new((0..3).map(|_| calls(&[("call_1", "get_weather")])));
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let caller = Caller::local(host_with(agent, [remote.toolbox()]));
    let [one, other, lost] = ["call-a", "call-b", "call-c"].map(|id| calling(&caller, id));
    let leaves = async {
        let body = json!({"input": PROMPT, "stream": true});
        let mut reader = Reader::new(lost.open(&body).await);
        reader.until("response.output_item.added").await;
        for _ in 0..3 {
            gate.arrival().await;
        }
        drop(reader);
        crate::support::sessions::until(|| remote.ends() == 1).await;
        gate.open();
    };
    let (one, other, ()) = tokio::join!(one.say(PROMPT, false), other.say(PROMPT, false), leaves);
    assert_eq!(links(&one.answer()), [link("call-a")]);
    assert_eq!(links(&other.answer()), [link("call-b")]);
    assert_eq!(client.calls(), 3);
    assert_eq!(remote.ends(), 3);
}
