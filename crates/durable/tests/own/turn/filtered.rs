//! Middleware takes a message away, and then the worker dies.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ChatResponse, Message};
use agent_framework_core::{
    AgentContext, ClientInfo, Middleware, MiddlewareFuture, MiddlewareSet, Next,
};
use agent_framework_durable::worker::{EntityHandler as _, StateWrite};
use agent_framework_durable::{DurableAgent, Journal, MemoryJournal};
use agent_framework_testkit::{FakeClient, ManualClock, in_time, say};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::{call, endless, text, turn};

/// Lets only the message "B" through.
struct OnlyB;

impl Middleware<AgentContext> for OnlyB {
    fn handle<'a>(
        &'a self,
        run: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        run.request.input.retain(|message| message.text() == "B");
        Box::pin(async move { next.run(run).await })
    }
}

/// An answer of a service that keeps the conversation under this id.
fn kept(mut answer: ChatResponse, conversation: &str) -> ChatResponse {
    answer.conversation_id = Some(conversation.to_owned());
    answer
}

/// A request with these messages. The text of each message is its id, too.
fn request(turn: &str, ids: &[&str]) -> Value {
    let messages = ids.iter().map(|id| {
        let mut message = Message::user(*id);
        message.message_id = Some((*id).to_owned());
        json!(message)
    });
    let messages: Vec<Value> = messages.collect();
    json!({
        "message": "", "correlationId": turn,
        "contextMessages": messages, "contextMessageIds": ids,
    })
}

fn texts(client: &FakeClient, place: usize) -> Vec<String> {
    let requests = client.requests();
    let messages = requests[place].messages.visible();
    messages.map(Message::text).collect()
}

/// The service never got "A", so the caller can send it again. That is so after one dead worker, and after two.
#[tokio::test]
async fn a_message_that_never_went_out_can_come_again_after_a_dead_worker() {
    for deaths in [1, 2] {
        let started = Arc::new(Notify::new());
        let calls = (1..=deaths).map(|number| kept(call("send"), &format!("S{number}")));
        let client =
            FakeClient::new(calls.chain([kept(say("done"), "S8"), kept(say("next"), "S9")]));
        let client = client.with_info(ClientInfo {
            stores_by_default: true,
            ..ClientInfo::default()
        });
        let clock = ManualClock::new();
        let store = Arc::new(MemoryJournal::new());
        let worker = |is_filtered: bool| {
            let mut agent = ChatAgent::builder(client.clone())
                .name("agent")
                .tools(vec![endless(&started)]);
            if is_filtered {
                agent = agent.middleware(MiddlewareSet::new().with_agent(OnlyB));
            }
            let journal = Journal::new(Arc::clone(&store) as _).with_clock(Arc::new(clock.clone()));
            DurableAgent::new(Arc::new(agent.build().unwrap()))
                .unwrap()
                .with_journal(journal)
                .with_clock(Arc::new(clock.clone()))
        };
        let first = || {
            let mut turn = turn();
            turn.input = Some(request("c1", &["A", "B"]));
            turn
        };
        for _ in 0..deaths {
            let (worker, turn) = (worker(true), first());
            let dead = tokio::spawn(async move { worker.call(turn).await.is_ok() });
            in_time(started.notified()).await;
            dead.abort();
            assert!(dead.await.unwrap_err().is_cancelled());
            clock.advance(Duration::from_secs(61));
        }
        assert_eq!(texts(&client, 0), ["B"]);
        let reply = in_time(worker(true).call(first())).await.unwrap();
        let StateWrite::Replace(state) = reply.state.clone() else {
            panic!("the state must be saved");
        };
        assert_eq!(text(reply), "done");

        let mut second = turn();
        second.state = Some(state);
        second.input = Some(request("c2", &["A", "B", "C"]));
        let reply = in_time(worker(false).call(second)).await.unwrap();
        assert_eq!(text(reply), "next");
        assert_eq!(texts(&client, deaths + 1), ["A", "C"], "{deaths}");
    }
}
