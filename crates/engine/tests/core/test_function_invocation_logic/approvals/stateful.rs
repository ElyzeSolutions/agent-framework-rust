//! A batch in the session waits for a person and for the host. The answers can come in any order and in more than one run.
//!
//! The Python tests call a private function that puts the answers into the batch. These tests run the loop: when something is
//! missing, the model gets no request, and nothing runs.

use agent_framework_core::transcript::{Origin, Transcript};
use agent_framework_core::types::{Content, Message, Result};
use agent_framework_core::{Session, Tool, keys};
use agent_framework_engine::{LoopAnswer, RunEnd};
use agent_framework_testkit::{FakeClient, Play, broken_pair, options, say};
use serde_json::json;

use super::stateless::{approval, host, tools};
use super::{DONE, Seen, exchange, from_tool, host_result, seen, user, yes};

/// A session with a batch that waits for one approval and for these calls of the host.
pub(super) struct Batch {
    pub(super) request: Content,
    session: Session,
    tools: [Tool; 2],
    calls: Seen,
}

/// What a run with the batch did.
pub(super) enum Outcome {
    /// Something is missing. The caller got nothing, and the model got nothing.
    Waits,
    /// Everything was there. These are the results that the model got.
    Ran(Vec<String>),
    /// The answers contradict each other. This is the error.
    Refused(String),
}

impl Batch {
    /// `hosts` has the framework id and the `call_id` of each call.
    pub(super) fn new(hosts: &[(&str, &str)]) -> Self {
        let request = approval("approval-occurrence", "approval");
        Self::with(request, hosts)
    }

    pub(super) fn with(request: Content, hosts: &[(&str, &str)]) -> Self {
        let json = request.to_json();
        let mut items = vec![json!({"kind": "approval", "request": json})];
        items.extend(hosts.iter().map(|(id, call_id)| {
            let call = host(id, call_id).to_json();
            json!({"kind": "host", "request": call})
        }));
        let session = Session::new();
        let state = json!({
            "pending_approval_requests": [json],
            "pending_mixed_pause_batch": {"items": items},
        });
        session.set(keys::APPROVALS, state);
        let (tools, calls) = tools();
        Self {
            request,
            session,
            tools,
            calls,
        }
    }

    /// A run with messages of a history and with input of the caller.
    pub(super) async fn run(&self, history: Vec<Message>, input: Vec<Message>) -> Outcome {
        let before = seen(&self.calls).len();
        let mut conversation = Transcript::new();
        for message in history {
            conversation.push(message, Origin::History("in_memory".into()));
        }
        for message in input {
            conversation.push(message, Origin::Input);
        }
        let client = FakeClient::new([say(DONE)]);
        let play = Play::new(&client, options(&self.tools)).session(&self.session);
        let play = play.request(|request| request.messages = conversation.for_call());
        let end: Result<LoopAnswer> = play.whole().await;
        let ran = seen(&self.calls).len() - before;
        let answer = match end {
            Ok(answer) => answer,
            Err(error) => {
                assert_eq!((ran, client.calls()), (0, 0));
                return Outcome::Refused(error.to_string());
            }
        };
        if answer.end == RunEnd::Paused {
            assert_eq!((ran, client.calls()), (0, 0));
            assert_eq!(answer.response.messages, []);
            return Outcome::Waits;
        }
        assert_eq!((ran, client.calls()), (1, 1));
        assert_eq!(answer.response.text(), DONE);
        for request in client.requests() {
            assert_eq!(broken_pair(request.messages.visible()), None);
        }
        let lines = exchange(&client).into_iter();
        Outcome::Ran(lines.filter(|line| !line.ends_with("()")).collect())
    }

    /// A run with one message of the caller.
    pub(super) async fn answer(&self, contents: Vec<Content>) -> Outcome {
        self.run(Vec::new(), vec![user(contents)]).await
    }

    pub(super) fn yes(&self) -> Content {
        yes(&self.request)
    }
}

impl Outcome {
    #[track_caller]
    pub(super) fn assert_waits(&self) {
        assert!(matches!(self, Self::Waits), "something must be missing");
    }

    /// The results that the model got.
    #[track_caller]
    pub(super) fn results(self) -> Vec<String> {
        let Self::Ran(results) = self else {
            panic!("the batch must be complete");
        };
        results
    }

    #[track_caller]
    pub(super) fn assert_refused(&self, text: &str) {
        let Self::Refused(error) = self else {
            panic!("the answers must be refused");
        };
        assert!(error.contains(text), "{error}");
    }
}

/// The result of the guarded tool.
pub(super) const APPROVED: &str = "approval_func result";

#[tokio::test]
async fn test_stateful_mixed_batch_accepts_equivalent_idless_host_result_replay() {
    let request = approval("approval-occurrence", "shared");
    let batch = Batch::with(request, &[("host-occurrence", "shared")]);
    let result = || host_result(None, "shared", "host result");
    let end = batch.answer(vec![batch.yes(), result(), result()]).await;
    assert_eq!(end.results(), [APPROVED, "host result"]);
}

#[tokio::test]
async fn test_stateful_mixed_batch_assigns_idless_equal_result_to_unanswered_occurrence() {
    for is_identified_first in [true, false] {
        let hosts = [
            ("first-host-occurrence", "shared"),
            ("second-host-occurrence", "shared"),
        ];
        let batch = Batch::new(&hosts);
        let identified = host_result(Some("first-host-occurrence"), "shared", "same result");
        let without_id = host_result(None, "shared", "same result");
        let mut answers = vec![batch.yes(), identified, without_id];
        if !is_identified_first {
            answers.swap(1, 2);
        }
        let results = batch.answer(answers).await.results();
        assert_eq!(results, [APPROVED, "same result", "same result"]);
    }
}

#[tokio::test]
async fn test_stateful_mixed_batch_rejects_idless_replay_of_previously_staged_result() {
    let batch = Batch::new(&[
        ("host-occurrence-0", "shared"),
        ("host-occurrence-1", "shared"),
    ]);
    let identified = host_result(Some("host-occurrence-0"), "shared", "same result");
    let known = || vec![batch.yes(), identified.clone()];
    batch.answer(known()).await.assert_waits();

    let mut answers = known();
    answers.push(host_result(None, "shared", "same result"));
    let end = batch.answer(answers).await;
    end.assert_refused("Ambiguous id-less Host response");

    let mut answers = known();
    answers.push(host_result(None, "shared", "second result"));
    let results = batch.answer(answers).await.results();
    assert_eq!(results, [APPROVED, "same result", "second result"]);
}

#[tokio::test]
async fn test_stateful_mixed_batch_accepts_exact_host_results_across_messages() {
    let batch = Batch::new(&[("host-0", "host-0"), ("host-1", "host-1")]);
    batch.answer(vec![batch.yes()]).await.assert_waits();
    let results = ["host-0", "host-1"].map(|id| from_tool(vec![host_result(Some(id), id, id)]));
    let end = batch.run(Vec::new(), results.to_vec()).await;
    assert_eq!(end.results(), [APPROVED, "host-0", "host-1"]);
}

#[tokio::test]
async fn test_stateful_mixed_batch_accepts_idless_host_result_after_staged_approval() {
    let batch = Batch::new(&[("host", "host")]);
    batch.answer(vec![batch.yes()]).await.assert_waits();
    let old = from_tool(vec![host_result(None, "host", "historical")]);
    let end = batch.run(vec![old], vec![Message::user("later")]).await;
    end.assert_waits();
    let current = from_tool(vec![host_result(None, "host", "current")]);
    let end = batch.run(Vec::new(), vec![current]).await;
    assert_eq!(end.results(), [APPROVED, "current"]);
}
