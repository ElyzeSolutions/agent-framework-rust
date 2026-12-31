//! Something goes wrong at each use of the store of the notes, and at the save of the state. Other workers then get the same request.

use std::future::pending;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::ChatRequest;
use agent_framework_core::types::{Message, Role};
use agent_framework_durable::worker::Fault;
use agent_framework_testkit::{Reply, broken_pair};

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trouble {
    /// The worker dies, and the store did nothing.
    DeathBefore,
    /// The store did it, and the worker dies.
    DeathAfter,
    /// The store did nothing and gives an error.
    Refused,
    /// The store did it, and its answer is lost.
    LostAnswer,
}

/// The notes, with one trouble at the use with this number.
struct Troubled {
    store: MemoryJournal,
    trouble: Trouble,
    left: AtomicUsize,
    dead: Notify,
}

impl Troubled {
    async fn around<T>(&self, work: BoxFuture<'_, Result<T>>) -> Result<T> {
        let count = |left: usize| left.checked_sub(1);
        let left = self
            .left
            .try_update(Ordering::SeqCst, Ordering::SeqCst, count);
        if left != Ok(1) {
            return work.await;
        }
        if matches!(self.trouble, Trouble::DeathAfter | Trouble::LostAnswer) {
            work.await?;
        }
        if matches!(self.trouble, Trouble::Refused | Trouble::LostAnswer) {
            return Err(Error::new(ErrorKind::Storage, "The store is away."));
        }
        self.dead.notify_one();
        pending().await
    }
}

impl JournalStore for Troubled {
    fn read<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<Option<SavedNote>>> {
        Box::pin(self.around(self.store.read(key)))
    }

    fn write<'a>(
        &'a self,
        key: &'a TurnKey,
        expected: Option<&'a str>,
        note: JournalNote,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        Box::pin(self.around(self.store.write(key, expected, note)))
    }

    fn remove<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.around(self.store.remove(key)))
    }

    fn remove_session<'a>(
        &'a self,
        session: &'a str,
        expires: SystemTime,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.around(self.store.remove_session(session, expires)))
    }

    fn purge(&self, now: SystemTime) -> BoxFuture<'_, Result<()>> {
        self.store.purge(now)
    }
}

const NAMES: [&str; 3] = ["one", "two", "three"];

/// Asks for two tools, then for a third one, then answers. In the next turn it only answers.
fn next(request: &ChatRequest) -> ChatResponse {
    let messages: Vec<Message> = request.messages.visible().cloned().collect();
    assert_eq!(broken_pair(&messages), None);
    let done = results(&messages);
    let has = |id: &str| done.iter().any(|(call, _)| *call == id);
    let call = |name: &str| Content::from(FunctionCall::new(format!("c-{name}"), name, "{}"));
    if !has("c-one") {
        answer(vec![call("one"), call("two")])
    } else if !has("c-three") {
        answer(vec![call("three")])
    } else {
        say("done")
    }
}

/// One conversation with a saved state.
struct Case {
    agent: DurableAgent,
    store: Arc<Troubled>,
    clock: ManualClock,
    client: FakeClient,
    tools: Vec<Tool>,
    state: Option<String>,
}

impl Case {
    fn new(trouble: Trouble, number: usize) -> Self {
        let tools = NAMES.map(|name| tool(name, &[], move |_| format!("{name} worked")));
        let client = FakeClient::new(std::iter::repeat_n(Reply::decide(next), 30));
        let clock = ManualClock::new();
        let store = Arc::new(Troubled {
            store: MemoryJournal::new(),
            trouble,
            left: AtomicUsize::new(number),
            dead: Notify::new(),
        });
        let agent = ChatAgent::builder(client.clone())
            .name("agent")
            .tools(tools.to_vec());
        let journal = Journal::new(Arc::clone(&store) as _).with_clock(Arc::new(clock.clone()));
        let agent = DurableAgent::new(Arc::new(agent.build().unwrap()))
            .unwrap()
            .with_journal(journal)
            // The clock goes on while a worker is dead, and the answers must stay for the last look.
            .with_delivery_window(Duration::from_hours(1))
            .with_clock(Arc::new(clock.clone()));
        Self {
            agent,
            store,
            clock,
            client,
            tools: tools.into(),
            state: None,
        }
    }

    /// One delivery of a request. `None`: the scheduler must give it out again.
    async fn deliver(&self, id: &str) -> Option<EntityReply> {
        let mut call = turn();
        call.input = Some(json!({"message": id, "correlationId": id}));
        call.state.clone_from(&self.state);
        tokio::select! {
            reply = self.agent.call(call) => match reply {
                Ok(reply) => Some(reply),
                Err(Fault::Redeliver) => None,
                Err(Fault::Failed(error)) => panic!("{error}"),
            },
            () = self.store.dead.notified() => None,
        }
    }

    /// Delivers until there is an answer.
    async fn finish(&self, id: &str) -> EntityReply {
        for _ in 0..4 {
            // The next worker waits until the right of the dead one is over.
            let reply = tokio::time::timeout(Duration::from_mins(5), async {
                tokio::select! {
                    reply = self.deliver(id) => reply,
                    () = self.time_goes_on() => None,
                }
            });
            if let Some(reply) = reply.await.unwrap() {
                return reply;
            }
        }
        panic!("the turn never ends");
    }

    async fn time_goes_on(&self) {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            self.clock.advance(Duration::from_secs(1));
        }
    }

    fn save(&mut self, reply: &EntityReply) {
        if let StateWrite::Replace(state) = &reply.state {
            self.state = Some(state.clone());
        }
    }

    /// The last request has each tool with one true result, and each question once.
    fn check(&self, questions: &[&str], shown: &str) {
        let last = self.client.requests().pop().unwrap();
        let messages: Vec<Message> = last.messages.visible().cloned().collect();
        let texts: Vec<_> = messages
            .iter()
            .filter(|one| one.role == Role::USER)
            .collect();
        let texts: Vec<_> = texts.into_iter().map(Message::text).collect();
        assert_eq!(texts, questions, "{shown}");
        let done = results(&messages);
        assert_eq!(done.len(), NAMES.len(), "{shown}: {done:?}");
        for (name, tool) in NAMES.iter().zip(&self.tools) {
            let id = format!("c-{name}");
            let (_, text) = done.iter().find(|(call, _)| *call == id).unwrap();
            let is_true = match tool.call_count() {
                0 => text.contains("did not run") || text.contains("not known whether"),
                1 => *text == format!("{name} worked") || text.contains("not known whether"),
                _ => false,
            };
            assert!(is_true, "{shown}: {name} {}: {text}", tool.call_count());
        }
    }
}

/// `false`: the store has no use with this number.
async fn is_reached(trouble: Trouble, number: usize, loses_state: bool) -> bool {
    let shown = format!("{trouble:?} {number} {loses_state}");
    let mut case = Case::new(trouble, number);
    let mut first = case.finish("first").await;
    case.check(&["first"], &shown);
    if loses_state {
        // The scheduler did not get the answer of the worker, so the request comes again with the old state.
        first = case.finish("first").await;
        case.check(&["first"], &shown);
    }
    case.save(&first);
    assert_eq!(text(first), "done", "{shown}");
    let second = case.finish("second").await;
    case.check(&["first", "second"], &shown);
    case.save(&second);
    assert_eq!(text(second), "done", "{shown}");
    let known = case.client.calls();
    assert_eq!(text(case.finish("first").await), "done", "{shown}");
    assert_eq!(case.client.calls(), known, "{shown}");
    case.store.left.load(Ordering::SeqCst) == 0
}

#[tokio::test(start_paused = true)]
async fn no_tool_runs_twice_and_no_turn_is_lost_when_the_store_or_the_worker_fails() {
    for trouble in [
        Trouble::DeathBefore,
        Trouble::DeathAfter,
        Trouble::Refused,
        Trouble::LostAnswer,
    ] {
        for loses_state in [false, true] {
            let mut number = 1;
            while is_reached(trouble, number, loses_state).await {
                number += 1;
            }
            assert!(number > 15, "{trouble:?}: {number}");
        }
    }
}
