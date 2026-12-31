//! An agent with two histories, and one of them fails to save. The next run still has the question, the call and its result, each one
//! time.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Error, ErrorKind, FunctionCall, Message, Result};
use agent_framework_core::{AgentExt as _, BoxFuture, History, HistoryStore, Session, StopToken};
use agent_framework_testkit::{
    FakeClient, Reply, answer, broken_pair, describe, in_time, reloaded, say, tool, update,
};
use futures_util::StreamExt as _;

/// A store outside of the session.
#[derive(Clone)]
struct Shelf {
    id: &'static str,
    messages: Arc<Mutex<Vec<Message>>>,
    /// The save with this number fails, counted from now. 0: none.
    fails_at: Arc<AtomicUsize>,
}

impl Shelf {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            messages: Arc::default(),
            fails_at: Arc::default(),
        }
    }

    fn fail_at(&self, number: usize) {
        self.fails_at.store(number, Ordering::SeqCst);
    }

    fn lines(&self) -> Vec<String> {
        describe(&*self.messages.lock().unwrap())
    }
}

impl HistoryStore for Shelf {
    fn id(&self) -> &str {
        self.id
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        let messages = self.messages.lock().unwrap().clone();
        Box::pin(std::future::ready(Ok(messages)))
    }

    fn save<'a>(&'a self, _: &'a Session, new: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        let left = self.fails_at.load(Ordering::SeqCst);
        self.fails_at
            .store(left.saturating_sub(1), Ordering::SeqCst);
        Box::pin(async move {
            if left == 1 {
                return Err(Error::new(ErrorKind::Storage, "the disk is full"));
            }
            self.messages.lock().unwrap().extend_from_slice(new);
            Ok(())
        })
    }
}

/// How the run ends whose save fails.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    /// The model gives its answer.
    Good,
    /// A person stops the run in the middle of an answer.
    Stopped,
    /// The model fails after the tool. The save of the next try fails too.
    Failed,
}

const ENDS: [End; 3] = [End::Good, End::Stopped, End::Failed];

const NEEDED: [&str; 3] = [
    "user:text:go",
    "assistant:function_call:c1",
    "tool:function_result:c1",
];

fn count(lines: &[String], line: &str) -> usize {
    lines.iter().filter(|one| *one == line).count()
}

/// The save of a run fails in the `broken` store. Gives what the model gets in the next run.
async fn next_request(
    histories: [History; 2],
    broken: &Shelf,
    end: End,
    saves_each_call: bool,
) -> Vec<String> {
    let last = match end {
        End::Good => vec![say("one").into()],
        End::Stopped => vec![Reply::Silent(vec![update(vec![Content::text("half")])])],
        End::Failed => vec![
            Error::new(ErrorKind::ChatClient, "down").into(),
            say("one").into(),
        ],
    };
    let call = FunctionCall::new("c1", "work", "{}").into();
    let mut replies: Vec<Reply> = vec![answer(vec![call]).into()];
    replies.extend(last);
    replies.push(say("two").into());
    let client = FakeClient::new(replies);
    let ran = Arc::new(AtomicUsize::new(0));
    let runs = Arc::clone(&ran);
    let work = tool("work", &[], move |_| {
        runs.fetch_add(1, Ordering::SeqCst);
        "done".to_owned()
    });
    let [first, second] = histories;
    let agent = ChatAgent::builder(client.clone()).tools(work);
    let agent = agent.provider(first).provider(second);
    let agent = agent
        .save_each_call(saves_each_call)
        .save_stopped_runs(true);
    let (agent, session) = (agent.build().unwrap(), Session::new());

    let run = || agent.run("go").session(&session);
    if end == End::Stopped {
        let stop = StopToken::new();
        let mut stream = run().stop(&stop).stream();
        while in_time(stream.next()).await.unwrap().unwrap().text() != "half" {}
        broken.fail_at(1);
        stop.stop("the button");
        let error = in_time(stream.finish()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
    } else {
        if end == End::Failed {
            let error = in_time(run()).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::ChatClient);
        }
        // With a save after each call, the first one of this run has the call.
        let has_call_before = saves_each_call && end == End::Good;
        broken.fail_at(if has_call_before { 2 } else { 1 });
        let error = in_time(run()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);
    }
    assert_eq!(broken.fails_at.load(Ordering::SeqCst), 0, "no save failed");

    in_time(agent.run("next").session(&reloaded(&session)))
        .await
        .unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1, "the tool ran again");
    let requests = client.requests();
    let messages = &requests.last().unwrap().messages;
    describe(messages.visible())
}

/// The audit has everything, but the model never reads it.
#[tokio::test]
async fn a_good_audit_does_not_hide_that_the_history_failed() {
    for end in ENDS {
        for saves_each_call in [false, true] {
            for is_audit_first in [false, true] {
                let (own, audit) = (Shelf::new("own"), Shelf::new("audit"));
                let mut histories = [
                    History::new(own.clone()),
                    History::new(audit.clone()).write_only(),
                ];
                if is_audit_first {
                    histories.reverse();
                }
                let of = format!("{end:?} {saves_each_call} {is_audit_first}");
                let request = next_request(histories, &own, end, saves_each_call).await;
                let mut expected = NEEDED.to_vec();
                if end == End::Stopped {
                    expected.push("assistant:text:half");
                }
                expected.push("user:text:next");
                assert_eq!(request, expected, "{of}");
                // The history has it now too.
                expected.push("assistant:text:two");
                assert_eq!(own.lines(), expected, "{of}");
                for line in NEEDED {
                    assert!(count(&audit.lines(), line) >= 1, "{of}: {line}");
                }
            }
        }
    }
}

/// The model reads the good history, so nothing comes from the session a second time.
#[tokio::test]
async fn the_good_one_of_two_histories_gets_nothing_twice() {
    for end in ENDS {
        for saves_each_call in [false, true] {
            for is_good_first in [false, true] {
                let (good, bad) = (Shelf::new("good"), Shelf::new("bad"));
                let mut histories = [History::new(bad.clone()), History::new(good.clone())];
                if is_good_first {
                    histories.reverse();
                }
                let of = format!("{end:?} {saves_each_call} {is_good_first}");
                let request = next_request(histories, &bad, end, saves_each_call).await;
                for line in NEEDED {
                    assert_eq!(count(&good.lines(), line), 1, "{of}: {line}");
                    // After a good save, the model gets a message from each of the two histories.
                    let most = if saves_each_call { 2 } else { 1 };
                    let sent = count(&request, line);
                    assert!((1..=most).contains(&sent), "{of}: {line} {request:?}");
                }
            }
        }
    }
}

/// One history has the questions and one the answers, and the model reads both.
#[tokio::test]
async fn a_question_stays_when_only_the_answers_were_saved() {
    for end in ENDS {
        for is_failing_first in [true, false] {
            let (questions, answers) = (Shelf::new("questions"), Shelf::new("answers"));
            let mut first = History::new(questions.clone());
            first.save_answers = false;
            let mut second = History::new(answers.clone());
            second.save_input = false;
            let mut histories = [first, second];
            if !is_failing_first {
                histories.reverse();
            }
            let request = next_request(histories, &questions, end, false).await;
            for line in NEEDED {
                assert_eq!(count(&request, line), 1, "{end:?}: {line} {request:?}");
            }
            let half = count(&request, "assistant:text:half");
            assert_eq!(half, usize::from(end == End::Stopped), "{request:?}");
            let asked = questions.lines();
            assert_eq!(count(&asked, "user:text:go"), 1, "{end:?}: {asked:?}");
        }
    }
}

/// Without a history that the model reads, the session keeps the results until each history has the input.
#[tokio::test]
async fn two_audits_both_count() {
    use agent_framework_agent::{HistoryMode, Providers, RunEnd};
    use agent_framework_core::Turn;
    use agent_framework_core::types::AgentResponse;

    for (first_fails, second_fails) in [(true, false), (false, true), (false, false)] {
        let (first, second) = (Shelf::new("first"), Shelf::new("second"));
        first.fail_at(usize::from(first_fails));
        second.fail_at(usize::from(second_fails));
        let audit = |shelf: &Shelf| Arc::new(History::new(shelf.clone()).write_only());
        let providers = Providers::new(vec![audit(&first), audit(&second)]).unwrap();
        let mut turn = Turn::default();
        turn.input = vec![Message::user("go")];
        let turn = turn.finish(AgentResponse::new(vec![Message::assistant("one")]));
        let heard = AtomicUsize::new(0);
        let input_saved = || {
            heard.fetch_add(1, Ordering::SeqCst);
            Ok(())
        };
        let end = providers.after_run(&turn, HistoryMode::AtEnd, RunEnd::Run, &input_saved);
        let is_good = !(first_fails || second_fails);
        assert_eq!(end.await.is_ok(), is_good);
        assert_eq!(heard.load(Ordering::SeqCst), usize::from(is_good));
    }
}

/// The request of a run whose saves were all good is a good one, too.
#[tokio::test]
async fn the_record_goes_after_the_last_history() {
    let (own, audit) = (Shelf::new("own"), Shelf::new("audit"));
    let histories = [
        History::new(own.clone()),
        History::new(audit.clone()).write_only(),
    ];
    let call = FunctionCall::new("c1", "work", "{}").into();
    let client = FakeClient::new([answer(vec![call]), say("one"), say("two")]);
    let [first, second] = histories;
    let agent = ChatAgent::builder(client.clone())
        .tools(tool("work", &[], |_| "done".to_owned()))
        .provider(first)
        .provider(second)
        .build()
        .unwrap();
    let session = Session::new();
    in_time(agent.run("go").session(&session)).await.unwrap();
    assert!(!session.contains(agent_framework_core::keys::SETTLEMENT));
    in_time(agent.run("next").session(&session)).await.unwrap();
    let requests = client.requests();
    assert_eq!(broken_pair(requests[2].messages.visible()), None);
    assert_eq!(requests[2].messages.visible().count(), 5);
    assert_eq!(own.lines(), audit.lines());
}
