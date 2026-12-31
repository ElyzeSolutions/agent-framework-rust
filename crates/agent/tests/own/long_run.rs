//! One conversation of 1,000 turns with tools, approvals, compaction, restarts and random stops. No message may get lost, and none may
//! come twice.
//!
//! The numbers come from a fixed seed, so each run of the test is the same.

use std::collections::{BTreeMap, BTreeSet};
use std::future::pending;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_compaction::{
    CompactionProvider, SlidingWindowStrategy, ToolResultCompactionStrategy,
};
use agent_framework_core::types::{AgentResponse, Content, FunctionCall, Message, Role};
use agent_framework_core::{
    AgentExt, BoxFuture, Compaction, History, RunEvent, RunObserver, Session, StopToken, Verdict,
};
use agent_framework_engine::pending_approvals;
use agent_framework_testkit::{
    FakeClient, Reply, answer, broken_pair, describe, in_time, reloaded, say, tool,
};
use futures_util::StreamExt;
use serde_json::json;

/// The numbers of `SplitMix64`. The same seed gives the same numbers on each machine.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// A number from 0 to `end` less one.
    fn below(&mut self, end: u64) -> u64 {
        self.next() % end
    }

    fn in_hundred(&mut self, times: u64) -> bool {
        self.below(100) < times
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Stop,
    Drop,
}

/// Ends the run at the event with this number.
struct AtEvent {
    left: AtomicUsize,
    end: End,
    stop: StopToken,
    is_reached: AtomicUsize,
}

impl RunObserver for AtEvent {
    fn event<'a>(&'a self, _: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        Box::pin(async move {
            if self.left.fetch_sub(1, Ordering::SeqCst) == 1 {
                self.is_reached.store(1, Ordering::SeqCst);
                match self.end {
                    End::Stop => self.stop.stop("the button"),
                    End::Drop => pending().await,
                }
            }
            Verdict::Continue
        })
    }
}

/// What must be in the history at the end.
#[derive(Default)]
struct Expected {
    questions: Vec<String>,
    answers: Vec<String>,
    /// The calls of a batch that waits for a person. When nobody answers, a history keeps them without a result.
    waiting: BTreeSet<String>,
    unanswered: BTreeSet<String>,
    refused: BTreeSet<String>,
}

struct Talk {
    random: Random,
    session: Session,
    ran: Arc<Mutex<Vec<String>>>,
    calls: usize,
    expected: Expected,
    saves_each_call: bool,
    stops: usize,
    restarts: usize,
}

impl Talk {
    fn new(seed: u64, saves_each_call: bool) -> Self {
        Self {
            random: Random(seed),
            session: Session::new(),
            ran: Arc::default(),
            calls: 0,
            expected: Expected::default(),
            saves_each_call,
            stops: 0,
            restarts: 0,
        }
    }

    fn agent(&self, client: &FakeClient) -> ChatAgent {
        let work = |name| {
            let ran = Arc::clone(&self.ran);
            tool(name, &["id"], move |arguments| {
                let id = arguments["id"].as_str().unwrap().to_owned();
                ran.lock().unwrap().push(id.clone());
                format!("result of {id}")
            })
        };
        // The stored history gets smaller after each run, and each request once more.
        let stored =
            CompactionProvider::new().with_after(Arc::new(SlidingWindowStrategy::new(12).unwrap()));
        let agent = ChatAgent::builder(client.clone())
            .provider(History::new(SessionHistory::new().skip_excluded()))
            .provider(stored)
            .compaction(Compaction::new(ToolResultCompactionStrategy::new(2)))
            .tools([work("work"), work("ask").needs_approval()])
            .save_each_call(self.saves_each_call)
            .save_stopped_runs(true);
        agent.build().unwrap()
    }

    /// The model calls some tools and then gives its answer.
    fn model(&mut self, turn: usize) -> Vec<Reply> {
        let mut replies = Vec::new();
        for _ in 0..self.random.below(4) {
            let calls = (0..=self.random.below(3)).map(|_| {
                self.calls += 1;
                let id = format!("call{}", self.calls);
                let name = if self.random.in_hundred(15) {
                    "ask"
                } else {
                    "work"
                };
                FunctionCall::new(&id, name, json!({"id": id}).to_string()).into()
            });
            replies.push(answer(calls.collect()).into());
        }
        replies.push(say(format!("answer {turn}")).into());
        replies
    }

    /// The person decides about all that waits, or asks something else.
    fn input(&mut self, turn: usize) -> Vec<Message> {
        let requests = pending_approvals(&self.session).unwrap();
        let mut input = Vec::new();
        if !requests.is_empty() && self.random.in_hundred(75) {
            let mut decisions = Vec::new();
            for request in requests.values() {
                let is_yes = self.random.in_hundred(70);
                let call = &request.as_approval_request().unwrap().function_call;
                if !is_yes {
                    let id = &call.as_function_call().unwrap().call_id;
                    self.expected.refused.insert(id.clone());
                }
                decisions.push(request.to_approval_response(is_yes).unwrap());
            }
            self.expected.waiting.clear();
            input.push(Message::new(Role::USER, decisions));
        } else {
            let left = std::mem::take(&mut self.expected.waiting);
            self.expected.unanswered.extend(left);
        }
        if input.is_empty() || self.random.in_hundred(20) {
            let question = format!("question {turn}");
            input.push(Message::user(question.clone()));
            self.expected.questions.push(question);
        }
        input
    }

    async fn turn(&mut self, turn: usize) {
        if self.random.in_hundred(10) {
            self.session = reloaded(&self.session);
            self.restarts += 1;
        }
        let input = self.input(turn);
        let has_decisions = input
            .iter()
            .flat_map(|message| &message.contents)
            .any(|content| content.as_approval_response().is_some());
        let client = FakeClient::new(self.model(turn));
        let agent = self.agent(&client);
        // A decision that a stop took away waits again, and then the ledger of this test would need the rules of the framework.
        let ends = !has_decisions && self.random.in_hundred(20);
        let end = if self.random.in_hundred(50) {
            End::Stop
        } else {
            End::Drop
        };
        let number = if ends {
            usize::try_from(1 + self.random.below(12)).unwrap()
        } else {
            usize::MAX
        };
        let stop = StopToken::new();
        let observer = Arc::new(AtEvent {
            left: number.into(),
            end,
            stop: stop.clone(),
            is_reached: AtomicUsize::new(0),
        });
        let run = agent.run(input).session(&self.session).stop(&stop);
        let mut stream = run.observer(Arc::<AtEvent>::clone(&observer)).stream();
        let is_reached = || observer.is_reached.load(Ordering::SeqCst) == 1;
        let mut is_over = false;
        in_time(async {
            while !(is_over || end == End::Drop && is_reached()) {
                let next = tokio::time::timeout(Duration::from_millis(1), stream.next()).await;
                is_over = next.is_ok_and(|next| !matches!(next, Some(Ok(_))));
            }
        })
        .await;
        if is_reached() {
            self.stops += 1;
            drop(stream);
        } else {
            let answer = in_time(stream.finish()).await;
            self.keep(&answer.unwrap_or_else(|error| panic!("turn {turn}: {error}")));
        }
        for request in client.requests() {
            let messages: Vec<&Message> = request.messages.visible().collect();
            let lines = describe(messages.iter().copied());
            assert_eq!(broken_pair(messages), None, "turn {turn}: {lines:#?}");
        }
        // A run that stopped can have asked a person too.
        for request in pending_approvals(&self.session).unwrap().values() {
            let call = &request.as_approval_request().unwrap().function_call;
            let id = &call.as_function_call().unwrap().call_id;
            self.expected.waiting.insert(id.clone());
        }
    }

    fn keep(&mut self, answer: &AgentResponse) {
        if answer.user_input_requests().next().is_none() {
            self.expected.answers.push(answer.text());
            return;
        }
        // The free calls beside the one that waits belong to the same batch.
        let last = answer.messages.iter().rev();
        let mut calls = last.map(|message| &message.contents);
        let batch =
            calls.find(|contents| contents.iter().any(|one| one.as_function_call().is_some()));
        let calls = batch.into_iter().flatten();
        let calls = calls.filter_map(Content::as_function_call);
        self.expected
            .waiting
            .extend(calls.map(|call| call.call_id.clone()));
    }

    /// All messages, also the ones that compaction hid.
    async fn history(&self) -> Vec<String> {
        let store = SessionHistory::new();
        let messages = agent_framework_core::HistoryStore::load(&store, &self.session).await;
        let messages = messages.unwrap();
        for message in &messages {
            assert!(!message.contents.is_empty(), "an empty message");
        }
        describe(&messages)
    }

    async fn check(&self) {
        let history = self.history().await;
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for line in &history {
            *counts.entry(line).or_default() += 1;
        }
        let count = |line: String| counts.get(line.as_str()).copied().unwrap_or_default();
        for text in &self.expected.questions {
            assert_eq!(count(format!("user:text:{text}")), 1, "{text}");
        }
        for text in &self.expected.answers {
            assert_eq!(count(format!("assistant:text:{text}")), 1, "{text}");
        }
        let ran = self.ran.lock().unwrap();
        let ran_once: BTreeSet<&String> = ran.iter().collect();
        assert_eq!(
            ran_once.len(),
            ran.len(),
            "a tool ran two times for one call"
        );
        let is_open = |id: &String| {
            self.expected.waiting.contains(id) || self.expected.unanswered.contains(id)
        };
        for number in 1..=self.calls {
            let id = format!("call{number}");
            let calls = count(format!("assistant:function_call:{id}"));
            let results = count(format!("tool:function_result:{id}"));
            assert!(
                calls <= 1 && results <= 1,
                "{id}: {calls} calls, {results} results"
            );
            if !is_open(&id) {
                assert_eq!(calls, results, "{id}");
            }
            if ran_once.contains(&id) {
                assert_eq!(results, 1, "{id} ran, and its result is lost");
                assert!(!self.expected.refused.contains(&id), "{id} was refused");
            }
        }
        // The questions stand in their order.
        let asked = history
            .iter()
            .filter_map(|line| line.strip_prefix("user:text:"));
        assert!(asked.eq(self.expected.questions.iter().map(String::as_str)));
    }
}

async fn thousand_turns(seed: u64, saves_each_call: bool) {
    let mut talk = Talk::new(seed, saves_each_call);
    for turn in 0..1_000 {
        talk.turn(turn).await;
    }
    talk.check().await;
    let Talk {
        stops, restarts, ..
    } = talk;
    assert!(
        stops > 80 && restarts > 60,
        "{stops} stops, {restarts} restarts"
    );
    let answers = talk.expected.answers.len();
    let refused = talk.expected.refused.len();
    assert!(
        answers > 500 && refused > 20,
        "{answers} answers, {refused} refused"
    );
}

#[tokio::test]
async fn a_thousand_turns_keep_one_history() {
    thousand_turns(1, false).await;
}

#[tokio::test]
async fn a_thousand_turns_that_save_each_call_keep_one_history() {
    thousand_turns(2, true).await;
}
