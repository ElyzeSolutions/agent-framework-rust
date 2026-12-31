//! A worker dies at each step of a run, and the next one goes on.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::types::{ChatResponse, Content, FunctionCall, Message};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatRequest, ClientInfo, History, RunEvent, RunObserver, Session,
    StopToken, Tool, Verdict,
};
use agent_framework_durable::journal::{Claim, JournalObserver, MemoryJournal, TurnJournal};
use agent_framework_testkit::{
    FakeClient, Reply, answer, broken_pair, in_time, results, say, tool,
};
use serde_json::json;

use super::{journal, key, wait};

/// Ends the process at one event. The event is over then: the notes about it are written.
struct Death {
    left: AtomicUsize,
    dead: StopToken,
}

impl RunObserver for Death {
    fn event<'a>(&'a self, _: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        Box::pin(async {
            let left = self
                .left
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                });
            if left == Ok(1) {
                self.dead.stop("the process ends here");
                std::future::pending::<()>().await;
            }
            Verdict::Continue
        })
    }
}

fn calls(names: &[&str]) -> ChatResponse {
    let calls = names.iter();
    let calls =
        calls.map(|name| Content::from(FunctionCall::new(format!("c-{name}"), *name, "{}")));
    answer(calls.collect())
}

/// Who has the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keeper {
    /// The session, saved at the end of the run.
    Session,
    /// The session, saved after each model call.
    SessionEachCall,
    /// The service of the model. Each answer has an id, and the next request names it.
    Service,
}

/// Asks for two tools, then for a third one, then answers. It looks only at the conversation, as a real model.
fn next_answer(messages: &[Message]) -> ChatResponse {
    assert_eq!(broken_pair(messages), None);
    let done = results(messages);
    let has = |id: &str| done.iter().any(|(call, _)| *call == id);
    if !has("c-one") {
        calls(&["one", "two"])
    } else if !has("c-three") {
        calls(&["three"])
    } else {
        say("done")
    }
}

/// The model, and the last conversation that it saw.
fn model(keeper: Keeper) -> (FakeClient, Arc<Mutex<Vec<Message>>>) {
    let seen = Arc::<Mutex<Vec<Message>>>::default();
    let last = Arc::clone(&seen);
    let kept = Mutex::new(Vec::<Vec<Message>>::new());
    let rule = move |request: &ChatRequest| {
        let mut kept = kept.lock().unwrap();
        let old = request.options.conversation_id.as_ref();
        let old = old.map(|id| kept[id.parse::<usize>().unwrap()].clone());
        let mut messages = old.unwrap_or_default();
        messages.extend(request.messages.visible().cloned());
        last.lock().unwrap().clone_from(&messages);
        let mut answer = next_answer(&messages);
        if keeper == Keeper::Service {
            messages.extend(answer.messages.iter().cloned());
            answer.conversation_id = Some(kept.len().to_string());
            kept.push(messages);
        }
        Reply::from(answer)
    };
    let client = FakeClient::new(std::iter::repeat_n(Reply::decide(rule), 10));
    let client = client.with_info(ClientInfo {
        stores_by_default: keeper == Keeper::Service,
        ..ClientInfo::default()
    });
    (client, seen)
}

fn agent(client: &FakeClient, tools: &[Tool], keeper: Keeper) -> ChatAgent {
    let mut agent = ChatAgent::builder(client.clone())
        .tools(tools.to_vec())
        .save_each_call(keeper == Keeper::SessionEachCall);
    if keeper != Keeper::Service {
        agent = agent.provider(History::new(SessionHistory::new()));
    }
    agent.build().unwrap()
}

/// One worker. `None`: it died.
async fn work(agent: &ChatAgent, turn: Arc<TurnJournal>, dies_at: usize) -> Option<Session> {
    let left = turn.left().await.unwrap();
    let has_input = left.as_ref().is_some_and(|left| left.has_input);
    let input: &[&str] = if has_input { &[] } else { &["go"] };
    let session = left.map_or_else(|| Session::with_id("s1"), |left| left.session);
    let dead = StopToken::new();
    let death = Death {
        left: AtomicUsize::new(dies_at),
        dead: dead.clone(),
    };
    let observer = JournalObserver::new(Arc::clone(&turn), session.clone(), Some(Arc::new(death)));
    let run = agent
        .run(input.to_vec())
        .session(&session)
        .observer(Arc::new(observer));
    let answer = tokio::select! {
        answer = run => answer.unwrap(),
        _ = dead.stopped() => return None,
    };
    turn.finish(json!(answer.text())).await.unwrap();
    Some(session)
}

#[tokio::test]
async fn no_tool_runs_twice_when_the_worker_dies_at_any_event() {
    let mut deaths = 0;
    for keeper in [Keeper::Session, Keeper::SessionEachCall, Keeper::Service] {
        for dies_at in 1.. {
            let names = ["one", "two", "three"];
            let tools = names.map(|name| tool(name, &[], move |_| format!("{name} worked")));
            let (client, seen) = model(keeper);
            let agent = agent(&client, &tools, keeper);
            let (journal, clock) = journal(Arc::new(MemoryJournal::new()));
            let Claim::Ours(turn) = journal.claim(&key()).await.unwrap() else {
                panic!("nobody else is there");
            };
            let is_alive = in_time(work(&agent, turn, dies_at)).await.is_some();
            if !is_alive {
                deaths += 1;
                wait(&clock);
                let Claim::Ours(turn) = journal.claim(&key()).await.unwrap() else {
                    panic!("the first worker is dead");
                };
                in_time(work(&agent, turn, usize::MAX)).await.unwrap();
            }
            let shown = format!("dies at {dies_at}, {keeper:?}");
            let Claim::Finished(answer) = journal.claim(&key()).await.unwrap() else {
                panic!("{shown}");
            };
            assert_eq!(answer, json!("done"), "{shown}");
            let last = seen.lock().unwrap();
            let sent = results(last.iter());
            assert_eq!(sent.len(), 3, "{shown}: {sent:?}");
            for (name, tool) in names.iter().zip(&tools) {
                let id = format!("c-{name}");
                let (_, text) = sent.iter().find(|(call, _)| *call == id).unwrap();
                let runs = tool.call_count();
                assert!(runs <= 1, "{shown}: {name} ran {runs} times");
                let is_true = if text.contains("not known whether") {
                    // The worker died between the note about the start and the one about the result.
                    true
                } else if text.contains("did not run") {
                    runs == 0
                } else {
                    runs == 1 && *text == format!("{name} worked")
                };
                assert!(is_true, "{shown}: {name} ran {runs} times: {text}");
            }
            let input = last.iter().filter(|message| message.text() == "go");
            assert_eq!(input.count(), 1, "{shown}");
            if is_alive {
                break;
            }
        }
    }
    assert!(deaths >= 40, "{deaths}");
}
