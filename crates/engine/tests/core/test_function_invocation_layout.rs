//! A result stands directly behind its call in the input of the model. Services refuse a message between the two.
//!
//! The Python tests call the pass itself. Here a run gets the messages, and the test looks at the first request.

use std::collections::HashSet;

use agent_framework_core::types::{Content, JsonMap, Message, Role};
use agent_framework_core::{ChatOptions, Session, keys};
use agent_framework_testkit::{
    FakeAgent, FakeClient, Play, Reply, answer, history, kinds, options, say, tool,
};
use serde_json::json;

/// Messages from texts like `assistant: call:c1 text`. The parts are `call`, `result`, `request`, `approval`, `text` and `reasoning`.
fn layout(specs: &[&str]) -> Vec<Message> {
    let call = |id: &str| Content::function_call(id, "tool", JsonMap::new());
    let request = |id: &str| Content::approval_request(format!("approval-{id}"), call(id));
    let part = |token: &str| {
        let (kind, id) = token.split_once(':').unwrap_or((token, ""));
        match kind {
            "call" => call(id),
            "result" => Content::function_result(id, "ok"),
            "request" => request(id),
            "approval" => request(id).to_approval_response(true).unwrap(),
            "text" => Content::text("note"),
            _ => Content::reasoning("thinking"),
        }
    };
    let messages = specs.iter().enumerate().map(|(number, spec)| {
        let (role, tokens) = spec.split_once(':').unwrap();
        let contents = tokens.split_whitespace().map(part).collect();
        let mut message = Message::new(Role::from(role.to_owned()), contents);
        message.message_id = Some(number.to_string());
        message
    });
    messages.collect()
}

/// The form that [`layout`] reads. Approvals do not count: the loop can take them out, and a service does not see them.
fn shape(messages: &[Message]) -> Vec<String> {
    let token = |content: &Content| match content.type_name() {
        "function_call" => Some(format!("call:{}", content.as_function_call()?.call_id)),
        "function_result" => Some(format!("result:{}", content.as_function_result()?.call_id)),
        "text" => Some("text".to_owned()),
        "text_reasoning" => Some("reasoning".to_owned()),
        _ => None,
    };
    let lines = messages.iter().filter_map(|message| {
        let tokens: Vec<String> = message.contents.iter().filter_map(token).collect();
        let line = format!("{}: {}", message.role.as_str(), tokens.join(" "));
        (!tokens.is_empty()).then_some(line)
    });
    lines.collect()
}

/// The messages that the model gets.
async fn sent(messages: Vec<Message>) -> Vec<Message> {
    let client = FakeClient::new::<Reply>([]);
    let play = Play::new(&client, ChatOptions::default()).messages(messages);
    play.whole().await.unwrap();
    let requests = client.requests();
    requests[0].messages.visible().cloned().collect()
}

#[tokio::test]
async fn test_result_moves_up_behind_its_call() {
    let cases: [(&[&str], &[&str]); 4] = [
        (
            &[
                "user: text",
                "assistant: call:c1",
                "user: text",
                "tool: result:c1",
            ],
            &[
                "user: text",
                "assistant: call:c1",
                "tool: result:c1",
                "user: text",
            ],
        ),
        (
            &[
                "assistant: call:c1",
                "user: approval:c1 text",
                "tool: result:c1",
                "assistant: text",
            ],
            &[
                "assistant: call:c1",
                "tool: result:c1",
                "user: approval:c1 text",
                "assistant: text",
            ],
        ),
        (
            &[
                "assistant: call:c1 call:c2",
                "user: text",
                "tool: result:c1",
                "assistant: text",
                "tool: result:c2",
            ],
            &[
                "assistant: call:c1 call:c2",
                "tool: result:c1",
                "tool: result:c2",
                "user: text",
                "assistant: text",
            ],
        ),
        (
            &[
                "assistant: call:c1",
                "user: text",
                "assistant: call:c2",
                "tool: result:c2",
                "tool: result:c1",
            ],
            &[
                "assistant: call:c1",
                "tool: result:c1",
                "user: text",
                "assistant: call:c2",
                "tool: result:c2",
            ],
        ),
    ];
    for (before, after) in cases {
        assert_eq!(shape(&sent(layout(before)).await), shape(&layout(after)));
    }
}

#[tokio::test]
async fn test_other_layouts_stay_as_they_are() {
    let cases: [&[&str]; 10] = [
        &[
            "user: text",
            "assistant: call:c1",
            "tool: result:c1",
            "assistant: text",
        ],
        &["assistant: call:c1", "user: approval:c1", "tool: result:c1"],
        &[
            "assistant: call:c1",
            "assistant: call:c2",
            "tool: result:c1 result:c2",
        ],
        &["user: text", "tool: result:c1"],
        &[
            "assistant: call:c1",
            "user: text",
            "tool: result:c1 result:c9",
        ],
        &["assistant: call:c1", "user: text", "tool: result:c1 text"],
        &[
            "assistant: call:c1",
            "assistant: reasoning",
            "tool: result:c1",
        ],
        &[
            "assistant: call:c1",
            "user: text",
            "assistant: reasoning",
            "tool: result:c1",
        ],
        &[
            "assistant: call:c1",
            "user: text",
            "assistant: call:c1",
            "tool: result:c1",
        ],
        &[
            "assistant: call:c1",
            "user: text",
            "assistant: call:c2",
            "tool: result:c1 result:c2",
        ],
    ];
    for specs in cases {
        let messages = layout(specs);
        assert_eq!(shape(&sent(messages.clone()).await), shape(&messages));
    }
}

/// Small random numbers. The same seed gives the same numbers.
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut number = self.0;
        number = (number ^ (number >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        number = (number ^ (number >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        usize::try_from((number ^ (number >> 31)) >> 33).unwrap() % end
    }

    fn pick<'a>(&mut self, values: &[&'a str]) -> &'a str {
        values[self.below(values.len())]
    }
}

/// A valid conversation with tool calls. `is_broken` puts plain messages between calls and results.
fn conversation(random: &mut Random, is_broken: bool) -> Vec<Message> {
    let mut specs: Vec<String> = Vec::new();
    for turn in 0..=random.below(4) {
        let count = 1 + random.below(3);
        let ids: Vec<String> = (0..count)
            .map(|number| format!("t{turn}c{number}"))
            .collect();
        let join = |kind: &str| {
            let parts: Vec<String> = ids.iter().map(|id| format!("{kind}:{id}")).collect();
            parts.join(" ")
        };
        specs.push("user: text".to_owned());
        specs.push(format!("assistant: {}", join("call")));
        let mut results: Vec<String> = Vec::new();
        if random.below(10) < 3 {
            results.push(format!("tool: {}", join("result")));
        } else {
            for id in &ids {
                results.insert(
                    random.below(results.len() + 1),
                    format!("tool: result:{id}"),
                );
            }
        }
        for _ in 0..if is_broken { 1 + random.below(3) } else { 0 } {
            let approval = format!("user: approval:{} text", ids[0]);
            let plain = random
                .pick(&["user: text", "assistant: text", &approval])
                .to_owned();
            results.insert(random.below(results.len() + 1), plain);
        }
        specs.extend(results);
        specs.push("assistant: text".to_owned());
    }
    layout(&specs.iter().map(String::as_str).collect::<Vec<_>>())
}

/// True when all results stand directly behind their calls.
fn is_paired(messages: &[Message]) -> bool {
    let mut open: HashSet<&str> = HashSet::new();
    for message in messages {
        for content in &message.contents {
            if let Some(result) = content.as_function_result() {
                if !open.remove(result.call_id.as_str()) {
                    return false;
                }
            } else if let Some(call) = content.as_function_call() {
                open.insert(&call.call_id);
            } else if !open.is_empty() {
                return false;
            }
        }
    }
    open.is_empty()
}

fn ids(messages: &[Message]) -> Vec<&str> {
    let ids = messages.iter().map(|message| message.message_id.as_deref());
    ids.map(Option::unwrap).collect()
}

#[tokio::test]
async fn test_valid_order_is_never_touched_and_broken_order_is_repaired() {
    for seed in 0..200 {
        let mut random = Random(seed);
        let valid = conversation(&mut random, false);
        assert!(is_paired(&valid), "{seed}");
        assert_eq!(ids(&sent(valid.clone()).await), ids(&valid), "{seed}");

        let broken = conversation(&mut random, true);
        let repaired = sent(broken.clone()).await;
        assert!(is_paired(&repaired), "{seed}: {:?}", shape(&repaired));
        let (mut before, mut after) = (ids(&broken), ids(&repaired));
        before.sort_unstable();
        after.sort_unstable();
        assert_eq!(before, after, "{seed}");
        assert_eq!(ids(&sent(repaired.clone()).await), ids(&repaired), "{seed}");
    }
}

#[tokio::test]
async fn test_the_pass_only_reorders_whatever_the_input_is() {
    let pool = [
        "call:c1",
        "call:c2",
        "result:c1",
        "result:c2",
        "result:c3",
        "text",
        "reasoning",
    ];
    for seed in 0..200 {
        let mut random = Random(seed);
        let specs: Vec<String> = (0..random.below(9))
            .map(|_| {
                let role = random.pick(&["user", "assistant", "tool"]);
                let parts: Vec<&str> = (0..random.below(4)).map(|_| random.pick(&pool)).collect();
                format!("{role}: {}", parts.join(" "))
            })
            .collect();
        let messages = layout(&specs.iter().map(String::as_str).collect::<Vec<_>>());
        let mut before = shape(&messages);
        let mut after = shape(&sent(messages).await);
        before.sort_unstable();
        after.sort_unstable();
        assert_eq!(before, after, "{seed}");
    }
}

/// Python calls the step that takes answered requests out. The whole loop also hides a call that still waits for a person.
#[tokio::test]
async fn test_requests_answered_by_a_result_leave_the_model_input() {
    let one: &[&str] = &["assistant: call:c1", "tool: result:c1"];
    let cases: [(&[&str], &[&str]); 5] = [
        (
            &[
                "assistant: call:c1",
                "assistant: request:c1",
                "tool: result:c1",
            ],
            one,
        ),
        (
            &["assistant: call:c1 request:c1 text", "tool: result:c1"],
            &["assistant: call:c1 text", "tool: result:c1"],
        ),
        (
            &[
                "assistant: call:c1 call:c2",
                "assistant: request:c1 request:c2",
                "tool: result:c1 result:c2",
            ],
            &["assistant: call:c1 call:c2", "tool: result:c1 result:c2"],
        ),
        (
            &[
                "assistant: call:c1 call:c2",
                "assistant: request:c1 request:c2",
                "tool: result:c1",
            ],
            one,
        ),
        (
            &[
                "assistant: call:c1",
                "assistant: request:c1",
                "user: approval:c1",
                "tool: result:c1",
            ],
            one,
        ),
    ];
    for (before, after) in cases {
        let sent = sent(layout(before)).await;
        let names = kinds(&sent);
        assert!(!names.contains(&"function_approval_request"), "{before:?}");
        assert!(sent.iter().all(|message| !message.contents.is_empty()));
        assert_eq!(shape(&sent), shape(&layout(after)));
    }
}

/// A request without a result behind it is not answered. It stays in the session, and the model does not see its call yet.
#[tokio::test]
async fn test_other_requests_stay_in_the_model_input() {
    let cases: [(&[&str], &[&str]); 2] = [
        (
            &["user: text", "assistant: call:c1", "assistant: request:c1"],
            &["user: text"],
        ),
        (
            &[
                "tool: result:c1",
                "assistant: call:c1",
                "assistant: request:c1",
            ],
            &["tool: result:c1"],
        ),
    ];
    for (before, after) in cases {
        let messages = layout(before);
        assert_eq!(shape(&sent(messages.clone()).await), shape(&layout(after)));

        let session = Session::new();
        let request = messages[2].contents[0].clone();
        let record = json!({"pending_approval_requests": [request.to_json()]});
        session.set(keys::APPROVALS, record);
        let client = FakeClient::new([say("first"), say("second")]);
        let tool = tool("tool", &[], |_| "ran".to_owned()).needs_approval();
        let options = options(std::slice::from_ref(&tool));
        let play = Play::new(&client, options.clone()).session(&session);
        play.messages(messages).whole().await.unwrap();
        assert_eq!(tool.call_count(), 0);
        let yes = Message::new(
            Role::USER,
            vec![request.to_approval_response(true).unwrap()],
        );
        let play = Play::new(&client, options).session(&session);
        play.messages(vec![yes]).whole().await.unwrap();
        assert_eq!(tool.call_count(), 1);
    }
    let specs = ["assistant: call:c1", "tool: result:c1", "assistant: text"];
    let messages = layout(&specs);
    assert_eq!(sent(messages.clone()).await, messages);
}

#[tokio::test]
async fn test_hosted_requests_stay_in_the_model_input() {
    let mut call = Content::function_call("c1", "tool", JsonMap::new());
    call.as_function_call_mut().unwrap().hosted = true;
    let request = Content::approval_request("c1", call.clone());
    let messages = vec![
        Message::new(Role::ASSISTANT, vec![call]),
        Message::new(Role::ASSISTANT, vec![request]),
        Message::tool(vec![Content::function_result("c1", "ok")]),
    ];
    assert_eq!(json!(sent(messages.clone()).await), json!(messages));
}

#[tokio::test]
async fn test_dropping_a_request_never_edits_the_stored_message() {
    let tool = tool("tool", &[], |_| "ok".to_owned()).needs_approval();
    let call = Content::function_call("c1", "tool", JsonMap::new());
    let client = FakeClient::new([answer(vec![Content::text("note"), call]), say("done")]);
    let agent = FakeAgent::new(&client, &[tool]);
    let session = Session::new();
    let first = agent.play("go", &session, false).await;
    let stored = history(&session);
    assert!(kinds(&stored).contains(&"function_approval_request"));
    let yes = first.requests()[0].to_approval_response(true).unwrap();
    let input = vec![Message::new(Role::USER, vec![yes])];
    let last = agent.play(input, &session, false).await;
    assert_eq!(last.response().text(), "done");
    let requests = client.requests();
    let sent: Vec<Message> = requests[1].messages.visible().cloned().collect();
    let expected = ["text", "text", "function_call", "function_result"];
    assert_eq!(kinds(&sent), expected);
    assert_eq!(history(&session)[..stored.len()], stored);
}
