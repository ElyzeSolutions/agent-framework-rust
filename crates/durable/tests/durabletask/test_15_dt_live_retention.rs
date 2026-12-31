//! A state near its limit, and a worker that dies, with the whole program and the saved text of the scheduler.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{ChatResponse, FunctionCall, JsonMap, Message};
use agent_framework_core::{ChatRequest, Tool};
use agent_framework_durable::backend::{EntitySignal, RunPhase};
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::durabletask::task_registry::Orchestration;
use agent_framework_durable::{Backend, DurableAgent, Retention, StateBudget};
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, results, say};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::history::{loaded, plain};
use crate::town::{Town, agent};

const NAME: &str = "live-retention";
/// The scheduler takes no larger state.
const LIMIT: usize = 1024 * 1024;

fn entity() -> EntityId {
    EntityId::new(&format!("dafx-{NAME}"), "talk").unwrap()
}

/// Answers with the id of the newest question.
fn reply(request: &ChatRequest) -> ChatResponse {
    let messages: Vec<_> = request.messages.visible().collect();
    let asked = messages.iter().rfind(|one| one.role.as_str() == "user");
    let id = asked.unwrap().message_id.clone().unwrap();
    let mut answer = say(format!("answer:{id}"));
    answer.messages[0].message_id = Some(format!("{id}-answer"));
    answer
}

fn model() -> FakeClient {
    FakeClient::new(std::iter::repeat_n(Reply::decide(reply), 20))
}

/// One operation of the entity, as a step of an orchestration.
fn call(context: &mut Orchestration<'_, '_>, input: &Value) -> anyhow::Result<Value> {
    context.call_entity(&entity(), "run", Some(input))
}

fn open(agent: DurableAgent) -> Town {
    Town::open(|tasks| {
        agent.register(tasks).unwrap();
        tasks
            .orchestration("call", "", [], |context, input| call(context, &input))
            .unwrap();
    })
}

fn message(role: &str, id: &str, contents: &Value) -> Value {
    json!({"type": "message", "role": role, "message_id": id, "contents": contents})
}

fn question(id: &str, text: &str) -> Value {
    message("user", id, &json!([{"type": "text", "text": text}]))
}

/// A question with a file, a call and its result.
fn media(turn: &str) -> Vec<Value> {
    use base64::Engine as _;
    let file = format!("{turn}: inline document 界\n").repeat(256);
    let file = base64::engine::general_purpose::STANDARD.encode(file);
    let file = format!("data:text/plain;base64,{file}");
    vec![
        message(
            "user",
            &format!("{turn}-input"),
            &json!([
                {"type": "text", "text": format!("{turn}: {}", "context ".repeat(100))},
                {"type": "data", "uri": file, "media_type": "text/plain"},
            ]),
        ),
        tool_call(turn),
        tool_result(turn, &json!({"records": [turn, "界", false]})),
    ]
}

fn tool_call(turn: &str) -> Value {
    let call = json!([{"type": "function_call", "call_id": format!("{turn}-call"),
        "name": "lookup", "arguments": {"query": turn}}]);
    message("assistant", &format!("{turn}-call-message"), &call)
}

fn tool_result(turn: &str, result: &Value) -> Value {
    let result = json!([{"type": "function_result", "call_id": format!("{turn}-call"),
        "result": result}]);
    message("tool", &format!("{turn}-result-message"), &result)
}

fn request(turn: &str, messages: &[Value]) -> Value {
    json!({"message": "projected", "correlationId": turn, "contextMessages": messages})
}

/// The messages as the framework writes them, without marks.
fn clean<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<Value> {
    let messages = messages.into_iter().map(|message| {
        let mut message = plain(message.clone());
        for mark in ["_attribution", "_durable_input"] {
            message.additional_properties.remove(mark);
        }
        json!(message)
    });
    messages.collect()
}

fn read(messages: &[Value]) -> Vec<Value> {
    let messages: Vec<Message> = serde_json::from_value(json!(messages)).unwrap();
    clean(&messages)
}

fn sent(model: &FakeClient) -> Vec<Value> {
    clean(model.requests().last().unwrap().messages.visible())
}

fn ids(messages: &[Value]) -> BTreeSet<String> {
    let id = |one: &Value| one["message_id"].as_str().unwrap().to_owned();
    messages.iter().map(id).collect()
}

/// An error shows no large text.
fn check_same(one: &[Value], other: &[Value]) {
    assert_eq!(ids(one), ids(other));
    assert!(one.iter().eq(other), "a message has another content");
}

/// A call never stays without its result.
fn check_pairs(ids: &BTreeSet<String>) {
    let of = |end: &str| -> Vec<String> {
        let turns = ids.iter().filter_map(|id| id.strip_suffix(end));
        turns.map(str::to_owned).collect()
    };
    assert_eq!(of("-call-message"), of("-result-message"));
}

async fn text(town: &Town) -> String {
    town.hub
        .entity(&entity())
        .await
        .unwrap()
        .unwrap_or_default()
}

fn stored(text: &str) -> Vec<Value> {
    if text.is_empty() {
        return Vec::new();
    }
    let raw = serde_json::from_str(text).unwrap();
    clean(&loaded(&crate::state::read(&raw)))
}

fn data(text: &str) -> Value {
    serde_json::from_str::<Value>(text).unwrap()["data"].clone()
}

async fn signal(town: &Town, request: Value) {
    let signal = EntitySignal::new(entity(), "run", Some(request));
    town.hub.signal(signal).await.unwrap();
}

/// Waits until the state says that the turn succeeded.
async fn committed(town: &Town, turn: &str) -> String {
    in_time(async {
        loop {
            let text = text(town).await;
            if !text.is_empty()
                && let Some(end) = data(&text)["completionReceipts"].get(turn)
            {
                assert_eq!(end["outcome"], "succeeded");
                return text;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
}

#[tokio::test]
async fn test_live_media_pressure_cold_read_and_exact_model_input() {
    const BUDGET: usize = 50_000;
    let model = model();
    let rules = Retention::new().with_budget(StateBudget::Bytes(BUDGET as u64));
    let mut town = open(agent(NAME, &model, vec![]).with_retention(rules));
    // All messages that there ever were, in their order.
    let mut all: Vec<Value> = Vec::new();
    let mut before = String::new();
    for number in 0..9 {
        // The next worker knows only the saved text.
        if number == 8 {
            town.kill_worker();
            assert_eq!(text(&town).await, before);
            town.start_worker();
        }
        let turn = format!("turn-{number}");
        let inputs = if number == 8 {
            // The caller sends an old message again. It is gone, and it stays gone.
            assert!(!ids(&stored(&before)).contains("turn-0-input"));
            [media("turn-0"), vec![question("turn-8-input", "next")]].concat()
        } else {
            media(&turn)
        };
        signal(&town, request(&turn, &inputs)).await;
        let now = committed(&town, &turn).await;
        let new = if number == 8 {
            &inputs[3..]
        } else {
            &inputs[..]
        };
        let new = read(new);
        let wanted = [stored(&before), new.clone()].concat();
        check_same(&sent(&model), &wanted);
        all.extend(new);
        let text = json!([{"type": "text", "text": format!("answer:{turn}-input")}]);
        let mut end = message("assistant", &format!("{turn}-input-answer"), &text);
        end["author_name"] = NAME.into();
        all.extend(read(&[end]));

        let (left, kept) = (stored(&now), ids(&stored(&now)));
        let mut wanted = all.clone();
        wanted.retain(|one| kept.contains(one["message_id"].as_str().unwrap()));
        check_same(&left, &wanted);
        assert!(kept.contains(&format!("{turn}-input")));
        check_pairs(&kept);
        let gone = data(&now)["truncation"]["evictedMessageCount"].as_u64();
        assert_eq!(gone.unwrap_or(0), (all.len() - left.len()) as u64);
        assert!(now.len() * 100 < BUDGET * 85, "{}", now.len());
        // What is known about old turns does not go with their messages.
        for part in ["completionReceipts", "terminalResults"] {
            let known = |text: &str| -> JsonMap {
                serde_json::from_value(data(text)[part].clone()).unwrap()
            };
            assert_eq!(known(&now).len(), number + 1);
            if !before.is_empty() {
                let now = known(&now);
                assert!(known(&before).iter().all(|(turn, one)| now[turn] == *one));
            }
        }
        before = now;
    }
    assert!(all.len() - stored(&before).len() >= 4);
}

#[tokio::test]
async fn test_live_dts_default_pressure_and_opt_out_near_backend_limit() {
    let kinds = ["ascii", "unicode", "escaped", "tool-result"];
    for (kind, is_off) in kinds
        .iter()
        .flat_map(|kind| [(*kind, false), (*kind, true)])
    {
        let chunk = match kind {
            "unicode" => "界".repeat(66_000),
            "escaped" => "\"\\\n".repeat(33_333),
            "tool-result" => "x".repeat(199_000),
            _ => "x".repeat(200_000),
        };
        let model = model();
        let mut durable = agent(NAME, &model, vec![]);
        if is_off {
            durable = durable.with_retention(Retention::new());
        }
        let mut town = open(durable);
        let mut before = String::new();
        for number in 0..5 {
            let turn = format!("boundary-{number}");
            let inputs = if kind == "tool-result" {
                let result = tool_result(&turn, &json!({"data": chunk}));
                vec![
                    question(&format!("{turn}-input"), "tool"),
                    tool_call(&turn),
                    result,
                ]
            } else {
                vec![question(&format!("{turn}-input"), &chunk)]
            };
            signal(&town, request(&turn, &inputs)).await;
            let now = committed(&town, &turn).await;
            check_same(&sent(&model), &[stored(&before), read(&inputs)].concat());
            assert!(now.len() < LIMIT, "{kind} {}", now.len());
            check_pairs(&ids(&stored(&now)));
            let is_cut = data(&now).get("truncation").is_some();
            assert_eq!(
                is_cut,
                number == 4 && !is_off,
                "{kind} {number} {}",
                now.len()
            );
            if !is_off {
                assert!(now.len() * 100 < LIMIT * 85);
            }
            before = now;
        }
        assert_eq!(before.len() * 100 > LIMIT * 85, is_off, "{kind}");
        town.kill_worker();
        town.start_worker();
        if !is_off {
            let last = [question("cold-input", "cold")];
            signal(&town, request("cold", &last)).await;
            let now = committed(&town, "cold").await;
            check_same(&sent(&model), &[stored(&before), read(&last)].concat());
            let (old, new) = (data(&before), data(&now));
            let (old, new) = (&old["completionReceipts"], &new["completionReceipts"]);
            assert!(
                old.as_object()
                    .unwrap()
                    .iter()
                    .all(|(turn, end)| new[turn] == *end)
            );
        }
    }
}

/// The newest question alone is too large. The turn fails, and the caller can send a smaller one with the same id.
#[tokio::test]
async fn test_live_default_pressure_rejects_protected_state_without_losing_previous_commit() {
    let model = model();
    let town = open(agent(NAME, &model, vec![]));
    let seed = [question("seed-input", "keep this")];
    signal(&town, request("seed", &seed)).await;
    let before = committed(&town, "seed").await;
    let large = [question("protected-input", &"x".repeat(920_000))];
    let id = town.start("call", request("protected", &large)).await;
    let end = town.end(&id).await;
    assert_eq!(end.phase, RunPhase::Failed);
    let reason = end.failure.unwrap().message;
    assert!(reason.contains("capacity"), "{reason}");
    assert_eq!(text(&town).await, before);

    let small = [question("protected-input", "smaller")];
    signal(&town, request("protected", &small)).await;
    let now = committed(&town, "protected").await;
    let wanted = [stored(&before), read(&small)].concat();
    assert_eq!(sent(&model), wanted);
    let left = stored(&now);
    assert_eq!(left[..wanted.len()], wanted);
    assert_eq!(left.len(), wanted.len() + 1);
}

/// Without a journal the effect of a turn that was not saved happens again. A saved turn never runs again.
#[tokio::test]
async fn test_live_hard_stop_before_commit_repeats_effect_but_committed_duplicate_does_not() {
    let (entered, released) = (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(0)));
    let (enter, release) = (Arc::clone(&entered), Arc::clone(&released));
    let schema = json!({"type": "object", "properties": {}});
    let effect = Tool::with_schema("effect", "", schema, move |_: JsonMap, _| {
        let release = Arc::clone(&release);
        enter.add_permits(1);
        async move {
            release.acquire().await.unwrap().forget();
            "done".to_owned()
        }
    });
    let rule = |request: &ChatRequest| {
        let messages: Vec<_> = request.messages.visible().cloned().collect();
        let is_target = messages.last().unwrap().text() == "do it";
        if is_target && results(&messages).is_empty() {
            return answer(vec![FunctionCall::new("c1", "effect", "{}").into()]);
        }
        reply(request)
    };
    let model = FakeClient::new(std::iter::repeat_n(Reply::decide(rule), 10));
    let mut town = open(agent(NAME, &model, vec![effect.clone()]));
    signal(&town, request("seed", &[question("seed-input", "hi")])).await;
    let before = committed(&town, "seed").await;

    let target = request("target", &[question("target-input", "do it")]);
    signal(&town, target.clone()).await;
    in_time(entered.acquire()).await.unwrap().forget();
    let first = sent(&model);
    town.kill_worker();
    // The dead step is on another thread. It must be gone, or it could take the permit of the next one. Then the test and the tool have
    // the only two pointers.
    in_time(async {
        while Arc::strong_count(&released) > 2 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await;
    assert_eq!(text(&town).await, before);

    town.start_worker();
    in_time(entered.acquire()).await.unwrap().forget();
    assert_eq!(sent(&model), first);
    assert_eq!(text(&town).await, before);
    released.add_permits(1);
    let after = committed(&town, "target").await;
    assert_eq!((effect.call_count(), model.calls()), (2, 4));
    town.kill_worker();

    town.start_worker();
    signal(&town, target.clone()).await;
    let id = town.start("call", target).await;
    let again = town.output(&id).await;
    let saved = data(&after)["terminalResults"]["target"].clone();
    let texts: BTreeMap<_, _> = [("new", &again), ("old", &saved["response"])].into();
    for (name, answer) in texts {
        let last = answer["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(last["contents"][0]["text"], "answer:target-input", "{name}");
    }
    assert_eq!(text(&town).await, after);
    assert_eq!((effect.call_count(), model.calls()), (2, 4));
}
