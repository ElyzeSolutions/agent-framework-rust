//! One conversation that goes on over several runs.

use std::future::pending;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::transcript::Marks;
use agent_framework_core::types::{Content, FunctionCall, Message, Role};
use agent_framework_core::{
    AgentExt, BoxFuture, History, RunEvent, RunObserver, Session, StopToken, Tool, Verdict,
};
use agent_framework_engine::pending_approvals;
use futures_util::StreamExt;

use super::{Change, End, SweptPlace, WriteTrouble};
use crate::{FakeClient, Reply, answer, broken_pair, describe, reloaded, say, tool};

/// The settings of a conversation.
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is a dimension of the sweep"
)]
pub(super) struct Way {
    pub(super) saves_each_call: bool,
    pub(super) keeps_stopped_runs: bool,
    /// The run asks for an approval too.
    pub(super) has_approval: bool,
    /// After an error of the history the person sends the same message again.
    pub(super) sends_again: bool,
}

impl Way {
    pub(super) fn all() -> impl Iterator<Item = Self> {
        (0..16_u8).map(|number| {
            let is_set = |bit: u8| number & (1 << bit) != 0;
            Self {
                saves_each_call: is_set(0),
                keeps_stopped_runs: is_set(1),
                has_approval: is_set(2),
                sends_again: is_set(3),
            }
        })
    }
}

/// Ends the run at the event with this number.
struct AtEvent {
    number: usize,
    end: End,
    stop: StopToken,
    seen: AtomicUsize,
}

impl AtEvent {
    fn is_reached(&self) -> bool {
        self.seen.load(Ordering::SeqCst) >= self.number
    }
}

impl RunObserver for AtEvent {
    fn event<'a>(&'a self, _: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        Box::pin(async move {
            let number = self.seen.fetch_add(1, Ordering::SeqCst) + 1;
            if number == self.number {
                match self.end {
                    End::Stop => self.stop.stop("the button"),
                    // The reader leaves while the run waits here.
                    End::Drop => pending().await,
                    End::Write(_) => {}
                }
            }
            Verdict::Continue
        })
    }
}

pub(super) struct Chat {
    pub(super) name: String,
    way: Way,
    pub(super) place: SweptPlace,
    change: Option<Change>,
    /// The names of the tools that ran since the older turns.
    ran: Arc<Mutex<Vec<&'static str>>>,
    pub(super) session: Session,
}

fn call(id: &str, name: &str) -> Content {
    FunctionCall::new(id, name, "{}").into()
}

/// A free call beside one that needs an approval.
pub(super) fn asks(number: usize) -> Reply {
    let quick = call(&format!("quick{number}"), "quick");
    answer(vec![quick, call(&format!("asks{number}"), "asks")]).into()
}

pub(super) fn uses_tool(id: &str) -> Reply {
    answer(vec![call(id, "quick")]).into()
}

impl Chat {
    pub(super) fn new(place: SweptPlace, way: Way, change: Option<Change>, name: String) -> Self {
        Self {
            name,
            way,
            place,
            change,
            ran: Arc::default(),
            session: Session::new(),
        }
    }

    fn tool(&self, name: &'static str) -> Tool {
        let ran = Arc::clone(&self.ran);
        tool(name, &[], move |_| {
            ran.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(name);
            "done".to_owned()
        })
    }

    /// So often the tool ran.
    pub(super) fn count(&self, name: &str) -> usize {
        let ran = self.ran.lock().unwrap_or_else(PoisonError::into_inner);
        ran.iter().filter(|one| **one == name).count()
    }

    fn agent(&self, client: &FakeClient) -> ChatAgent {
        let mut agent = ChatAgent::builder(client.clone())
            .name("guide")
            .provider(History {
                store: (self.place.open)(),
                ..History::new(crate::SessionLog)
            })
            .save_stopped_runs(self.way.keeps_stopped_runs)
            .save_each_call(self.way.saves_each_call)
            .tools([self.tool("quick"), self.tool("asks").needs_approval()]);
        if let Some(change) = &self.change {
            agent = change(agent);
        }
        let agent = agent.build();
        agent.unwrap_or_else(|error| panic!("{}: {error}", self.name))
    }

    /// One more run, after the program saved the session and started again.
    pub(super) async fn run(&mut self, input: Message, answers: Vec<Reply>) {
        self.session = reloaded(&self.session);
        let client = FakeClient::new(answers);
        let agent = self.agent(&client);
        let end = self.in_time(agent.run(input).session(&self.session)).await;
        if let Err(error) = end {
            panic!("{}: {error}", self.name);
        }
        self.check_requests(&client);
    }

    /// Two turns with calls, and one with a call that nobody will approve.
    pub(super) async fn older_turns(&mut self) {
        let answers = vec![uses_tool("old1"), say("one").into()];
        self.run(Message::user("first"), answers).await;
        let two = answer(vec![call("old2", "quick"), call("old3", "quick")]);
        self.run(Message::user("second"), vec![two.into(), say("two").into()])
            .await;
        if self.way.has_approval {
            self.run(Message::user("third"), vec![asks(0)]).await;
        }
        self.ran
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Works until the event or the write, or to the end. `false`: the run has none with this number.
    pub(super) async fn run_to(&mut self, end: End, number: usize) -> bool {
        self.session = reloaded(&self.session);
        let first = if self.way.has_approval {
            asks(1)
        } else {
            uses_tool("quick1")
        };
        let client = FakeClient::new([first, say("done").into()]);
        let stop = StopToken::new();
        let observer = Arc::new(AtEvent {
            number,
            end,
            stop: stop.clone(),
            seen: AtomicUsize::new(0),
        });
        let troubles = &self.place.troubles;
        if let End::Write(trouble) = end {
            troubles.start(number, trouble);
        }
        let agent = self.agent(&client);
        let run = agent.run("work").session(&self.session).stop(&stop);
        let mut stream = run.observer(Arc::<AtEvent>::clone(&observer)).stream();
        let has_left = || match end {
            End::Drop => observer.is_reached(),
            End::Write(WriteTrouble::Silence) => troubles.has_hit(),
            _ => false,
        };
        let mut is_over = false;
        self.in_time(async {
            while !is_over && !has_left() {
                // A look at the clock lets the time of a test go on.
                let next = tokio::time::timeout(Duration::from_millis(1), stream.next()).await;
                is_over = next.is_ok_and(|next| !matches!(next, Some(Ok(_))));
            }
        })
        .await;
        drop(stream);
        troubles.end();
        self.check_requests(&client);
        match end {
            End::Write(_) => troubles.has_hit(),
            _ => observer.is_reached(),
        }
    }

    /// Ends a case that hangs, and says which one it is.
    async fn in_time<F: IntoFuture>(&self, work: F) -> F::Output {
        let end = tokio::time::timeout(Duration::from_secs(20), work).await;
        end.unwrap_or_else(|_| panic!("{}: the work must end in time", self.name))
    }

    /// The person says yes to all that waits.
    pub(super) fn yes(&self) -> Option<Message> {
        let requests = pending_approvals(&self.session).ok()?;
        let yes = requests.values();
        let yes: Vec<Content> = yes
            .filter_map(|one| one.to_approval_response(true).ok())
            .collect();
        (!yes.is_empty()).then(|| Message::new(Role::USER, yes))
    }

    /// Each call has one result directly behind it, and each result has its call.
    fn check_requests(&self, client: &FakeClient) {
        for request in client.requests() {
            let messages: Vec<&Message> = request.messages.visible().collect();
            let lines = describe(messages.iter().copied());
            let problem = broken_pair(messages);
            assert_eq!(problem, None, "{}: {lines:#?}", self.name);
        }
    }

    /// `is_whole`: no message was lost and nothing hid one.
    pub(super) async fn check_history(&self, is_whole: bool) {
        let history = (self.place.open)().load(&self.session).await;
        let history = history.unwrap_or_else(|error| panic!("{}: {error}", self.name));
        // The agent can take a call from its session when compaction hid the one in the history. So only the visible ones count.
        let is_visible = |message: &&Message| !Marks::read(&message.additional_properties).excluded;
        let history = describe(history.iter().filter(is_visible));
        let name = &self.name;
        let count = |line: &str| history.iter().filter(|one| *one == line).count();
        if is_whole && self.way.keeps_stopped_runs {
            assert_eq!(count("user:text:work"), 1, "{name}: {history:#?}");
        }
        for id in ["old1", "old2", "quick0", "asks0", "quick1", "asks1", "next"] {
            let calls = count(&format!("assistant:function_call:{id}"));
            let results = count(&format!("tool:function_result:{id}"));
            assert!(calls <= 1 && results <= 1, "{name}: {id} {history:#?}");
            // Nobody answered the older batch.
            let is_answered = !id.ends_with('0');
            if is_whole && is_answered {
                // Without the stopped run, the history can miss the calls that the person approved later.
                let is_lost = !self.way.keeps_stopped_runs && calls == 0;
                assert!(results == calls || is_lost, "{name}: {id} {history:#?}");
            }
        }
    }
}
