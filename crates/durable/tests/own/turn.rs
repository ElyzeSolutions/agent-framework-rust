//! A worker dies in the middle of a turn of an agent, and another one gets the same request.

mod batch;
mod sweep;

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, ChatResponse, Content, Error, ErrorKind, FunctionCall, JsonMap, Result,
};
use agent_framework_core::{BoxFuture, Tool};
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::journal::{JournalNote, JournalStore, SavedNote, TurnKey};
use agent_framework_durable::worker::{EntityCall, EntityHandler, EntityReply, StateWrite};
use agent_framework_durable::{DurableAgent, Journal, MemoryJournal};
use agent_framework_testkit::{
    ActingAgent, FakeClient, ManualClock, answer, in_time, results, say, tool,
};
use serde_json::{Value, json};
use tokio::sync::Notify;

fn call(name: &str) -> ChatResponse {
    let call = FunctionCall::new(format!("c-{name}"), name, "{}");
    answer(vec![Content::from(call)])
}

/// The work of this tool reaches the outside, and then its answer never comes.
fn endless(started: &Arc<Notify>) -> Tool {
    let started = Arc::clone(started);
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema("send", "", schema, move |_: JsonMap, _| {
        let started = Arc::clone(&started);
        async move {
            started.notify_one();
            std::future::pending::<String>().await
        }
    })
}

fn turn() -> EntityCall {
    let entity = EntityId::new("dafx-agent", "session").unwrap();
    let request = json!({"message": "private go", "correlationId": "c1"});
    EntityCall::new(entity, "run", Some(request))
}

fn text(reply: EntityReply) -> String {
    let answer: AgentResponse = serde_json::from_value(reply.result.unwrap()).unwrap();
    answer.text()
}

/// The request of a dead turn never comes again, so nobody asks for its notes.
#[tokio::test]
async fn old_notes_of_other_conversations_go_away_with_a_turn() {
    let client = FakeClient::new([say("one"), say("two")]);
    let clock = ManualClock::new();
    let store = Arc::new(MemoryJournal::new());
    let journal = Journal::new(Arc::clone(&store) as _).with_clock(Arc::new(clock.clone()));
    let lost = TurnKey::new("@dafx-agent@other", "lost");
    journal.claim(&lost).await.unwrap();
    let agent = ChatAgent::builder(client).name("agent").build().unwrap();
    let agent = DurableAgent::new(Arc::new(agent))
        .unwrap()
        .with_journal(journal)
        .with_clock(Arc::new(clock.clone()));
    in_time(agent.call(turn())).await.unwrap();
    tokio::task::yield_now().await;
    assert!(store.read(&lost).await.unwrap().is_some());
    clock.advance(Duration::from_hours(25));
    in_time(agent.call(turn())).await.unwrap();
    in_time(async {
        while store.read(&lost).await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn the_next_worker_goes_on_after_the_last_finished_step() {
    let started = Arc::new(Notify::new());
    let note = tool("note", &[], |_| "noted".to_owned());
    let send = endless(&started);
    let client = FakeClient::new([call("note"), call("send"), say("done")]);
    let clock = ManualClock::new();
    let store = Arc::new(MemoryJournal::new());
    let worker = || {
        let agent = ChatAgent::builder(client.clone())
            .name("agent")
            .tools(vec![note.clone(), send.clone()]);
        let journal = Journal::new(Arc::clone(&store) as _).with_clock(Arc::new(clock.clone()));
        DurableAgent::new(Arc::new(agent.build().unwrap()))
            .unwrap()
            .with_journal(journal)
            .with_clock(Arc::new(clock.clone()))
    };

    let first = worker();
    let first = tokio::spawn(async move { first.call(turn()).await.is_ok() });
    in_time(started.notified()).await;
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    // The right of the dead worker is over.
    clock.advance(Duration::from_secs(61));

    // The entity has no new state: the turn was not finished.
    let reply = in_time(worker().call(turn())).await.unwrap();
    assert_eq!(text(reply), "done");
    assert_eq!(note.call_count(), 1);
    assert_eq!(send.call_count(), 1);
    assert_eq!(client.calls(), 3);
    let requests = client.requests();
    let known = results(requests[2].messages.visible());
    assert_eq!(known.len(), 2, "{known:?}");
    assert_eq!(known[0], ("c-note", "noted"));
    assert_eq!(known[1].0, "c-send");
    assert!(known[1].1.contains("not known whether"), "{}", known[1].1);
}

/// A store with a limit, as each service has one.
struct Small(MemoryJournal);

impl JournalStore for Small {
    fn read<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<Option<SavedNote>>> {
        self.0.read(key)
    }

    fn write<'a>(
        &'a self,
        key: &'a TurnKey,
        expected: Option<&'a str>,
        note: JournalNote,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        if note.text.len() > 50_000 {
            let error = Error::new(ErrorKind::InvalidValue, "The note is too large.");
            return Box::pin(async { Err(error) });
        }
        self.0.write(key, expected, note)
    }

    fn remove<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        self.0.remove(key)
    }

    fn remove_session<'a>(
        &'a self,
        session: &'a str,
        expires: SystemTime,
    ) -> BoxFuture<'a, Result<()>> {
        self.0.remove_session(session, expires)
    }

    fn purge(&self, now: SystemTime) -> BoxFuture<'_, Result<()>> {
        self.0.purge(now)
    }
}

/// Each worker would stop at the same place, and the conversation would wait for all of them.
#[tokio::test]
async fn a_note_that_is_too_large_ends_the_turn_at_once() {
    let client = FakeClient::new([call("read"), say("never")]);
    let large = tool("read", &[], |_| "private".repeat(10_000));
    let agent = ChatAgent::builder(client.clone())
        .name("agent")
        .tools(vec![large.clone()]);
    let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
    let agent = agent.with_journal(Journal::new(Arc::new(Small(MemoryJournal::new()))));
    let answer = text(in_time(agent.call(turn())).await.unwrap());
    assert_eq!(answer, "InvalidValue: The note is too large.");
    assert_eq!((client.calls(), large.call_count()), (1, 1));
}

/// The reader of JSON has a limit. A state behind it would be lost with the whole conversation.
#[tokio::test]
async fn a_message_that_is_nested_too_deep_does_not_break_the_conversation() {
    let deep = |levels: usize| (0..levels).fold(json!(1), |inner, _| json!([inner]));
    let with = |levels: usize, is_in_message: bool| {
        let mut reply = answer(vec![Content::text("deep")]);
        let properties = if is_in_message {
            &mut reply.messages.first_mut().unwrap().additional_properties
        } else {
            &mut reply.additional_properties
        };
        properties.insert("deep".to_owned(), deep(levels));
        reply
    };
    // The framework refuses such a message itself. The rest of an answer comes to the state as it is.
    let refusals = [(true, "inside each other"), (false, "nested too deep")];
    let cases = refusals.into_iter().flat_map(|refusal| {
        let levels = [(100, true), (124, false), (200, false)];
        levels.map(|(levels, is_saved)| (levels, is_saved, refusal))
    });
    for (levels, is_saved, (is_in_message, refusal)) in cases {
        let client = FakeClient::new([with(levels, is_in_message), say("next")]);
        let agent = ChatAgent::builder(client).name("agent").build().unwrap();
        let agent = DurableAgent::new(Arc::new(agent)).unwrap();
        let first = in_time(agent.call(turn())).await.unwrap();
        let StateWrite::Replace(state) = first.state.clone() else {
            panic!("the state must be saved");
        };
        let first = text(first);
        assert_eq!(first == "deep", is_saved, "{levels}: {first}");
        assert!(is_saved || first.contains(refusal), "{levels}: {first}");
        let mut second = turn();
        second.state = Some(state);
        second.input = Some(json!({"message": "and now", "correlationId": "c2"}));
        let second = in_time(agent.call(second)).await.unwrap();
        assert_eq!(text(second), "next");
    }
}

/// The state of the entity was not saved, but the turn is complete: the model and the tools do not work again.
#[tokio::test]
async fn a_finished_turn_whose_state_got_lost_is_not_done_again() {
    let client = FakeClient::new([call("note"), say("done")]);
    let note = tool("note", &[], |_| "noted".to_owned());
    let journal = Journal::new(Arc::new(MemoryJournal::new()));
    let agent = ChatAgent::builder(client.clone())
        .name("agent")
        .tools(vec![note.clone()]);
    let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
    let agent = agent.with_journal(journal);
    let mut states = Vec::<Value>::new();
    for _ in 0..2 {
        let reply = in_time(agent.call(turn())).await.unwrap();
        let state = reply.state.clone();
        assert_eq!(text(reply), "done");
        let StateWrite::Replace(state) = state else {
            panic!("the state must be saved");
        };
        let state: Value = serde_json::from_str(&state).unwrap();
        states.push(state["data"]["conversationHistory"].clone());
    }
    assert_eq!(states[0], states[1]);
    assert_eq!(note.call_count(), 1);
    assert_eq!(client.calls(), 2);
}

/// All conversations would share its memory, and a new worker would not have it.
#[test]
fn an_agent_that_remembers_something_itself_is_refused() {
    let agent = Arc::new(ActingAgent::saying("ok").remembering());
    let error = DurableAgent::named("agent", agent).err().unwrap();
    assert!(error.message().contains("would share it"), "{error}");
}
