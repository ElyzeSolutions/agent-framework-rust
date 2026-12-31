//! An agent that is evaluated.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_core::types::{AgentResponse, ErrorKind, Message};
use agent_framework_core::{Agent, AgentInfo, AgentStream, ResponseStream, RunRequest, StopToken};
use agent_framework_evaluation::{
    AgentEvaluation, Case, Check, EvalCase, EvalContext, EvalItem, EvalResults, Evaluator,
    LocalEvaluator, keyword_check,
};
use tokio::time::timeout;

/// Waits for the stop when it is slow, and says then that it ended in order.
#[derive(Default)]
struct Worker {
    info: AgentInfo,
    is_slow: bool,
    runs: AtomicU32,
    sessions: Mutex<Vec<bool>>,
}

impl Agent for Worker {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.runs.fetch_add(1, Ordering::Relaxed);
        self.sessions
            .lock()
            .unwrap()
            .push(request.session.is_some());
        let (is_slow, stop) = (self.is_slow, request.stop);
        ResponseStream::generate(async move |_| {
            if is_slow {
                let reason = stop.stopped().await;
                let text = format!("ended in order: {}", reason.as_str());
                return Err(agent_framework_core::types::Error::new(
                    ErrorKind::Cancelled,
                    text,
                ));
            }
            Ok(AgentResponse::new(vec![Message::assistant("Done")]))
        })
    }
}

fn done() -> Check {
    keyword_check(["done"], Case::Ignore)
}

#[tokio::test]
async fn an_evaluation_without_evaluators_does_not_run_the_agent() {
    let worker = Worker::default();
    let error = AgentEvaluation::new(["Q"])
        .agent(&worker)
        .run()
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(worker.runs.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn each_question_has_a_conversation_of_its_own() {
    let worker = Worker::default();
    let evaluation = AgentEvaluation::new(["Q1", "Q2"])
        .agent(&worker)
        .check(done());
    let results = evaluation.run().await.unwrap();
    assert!(results[0].all_passed());
    assert_eq!(results[0].run_id, "Eval: agent");
    assert_eq!(*worker.sessions.lock().unwrap(), [false, false]);
}

#[tokio::test]
async fn the_name_of_a_run_is_the_given_one_or_the_id() {
    let mut worker = Worker::default();
    worker.info.id = "id-1".into();
    let run = || AgentEvaluation::new(["Q"]).agent(&worker).check(done());
    assert_eq!(run().run().await.unwrap()[0].run_id, "Eval: id-1");
    assert_eq!(
        run().name("nightly").run().await.unwrap()[0].run_id,
        "nightly"
    );
}

#[tokio::test]
async fn a_stop_lets_the_agent_end_in_order_and_starts_no_other_question() {
    let worker = Worker {
        is_slow: true,
        ..Worker::default()
    };
    let stop = StopToken::new();
    let evaluation = AgentEvaluation::new(["Q1", "Q2"]).agent(&worker);
    let run = evaluation.check(done()).stop(&stop).run();
    let ends = async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        stop.stop("enough");
    };
    let both = async { tokio::join!(run, ends).0 };
    let error = timeout(Duration::from_secs(10), both)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(
        error.message().contains("ended in order: enough"),
        "{error}"
    );
    assert_eq!(worker.runs.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn a_question_with_an_answer_and_an_open_one_can_be_together() {
    let worker = Worker::default();
    let old = AgentResponse::new(vec![Message::assistant("Not yet")]);
    let cases = [EvalCase::new("Q1").answered(old), EvalCase::new("Q2")];
    let evaluation = AgentEvaluation::new(cases).agent(&worker).repetitions(3);
    let results = evaluation.check(done()).run().await.unwrap();
    assert_eq!((results[0].passed(), results[0].failed()), (3, 1));
    assert_eq!(worker.runs.load(Ordering::Relaxed), 3);
}

/// A service that is not there.
struct Broken;

impl Evaluator for Broken {
    fn name(&self) -> &'static str {
        "Broken"
    }

    fn evaluate<'a>(
        &'a self,
        _items: &'a [EvalItem],
        context: &'a EvalContext,
    ) -> BoxFuture<'a, Result<EvalResults>> {
        let text = context.name.clone();
        Box::pin(async move {
            Err(agent_framework_core::types::Error::new(
                ErrorKind::Integration,
                text,
            ))
        })
    }
}

#[tokio::test]
async fn the_error_of_one_evaluator_ends_the_evaluation() {
    let worker = Worker::default();
    let evaluation = AgentEvaluation::new(["Q"]).agent(&worker).name("n");
    let evaluation = evaluation
        .evaluator(LocalEvaluator::new([done()]))
        .evaluator(Broken);
    let error = evaluation.run().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(error.message(), "n (Broken)");
}
