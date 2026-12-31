//! The run with decisions that is ready to use, seen from its client.

use agent_framework_durable::client::{DecidedHandle, DecidedState};
use agent_framework_durable::orchestration::{AfterWait, register_decided_runs};
use agent_framework_durable::{
    AgentSessionId, DurableClient, DurableRunRequest, DurableSession, Polling, RemoteAgent,
};

use super::*;

const DAY: Duration = Duration::from_hours(24);

/// A program with a client, and a worker that can die.
struct Office {
    hub: MemoryHub,
    clock: ManualClock,
    tasks: Arc<Tasks>,
    worker: Option<RunningWorker>,
    sent: Arc<Mutex<Vec<Value>>>,
    model: FakeClient,
}

impl Office {
    fn open(rounds: usize) -> Self {
        let (model, sent) = (model(rounds), Arc::<Mutex<Vec<Value>>>::default());
        let clock = ManualClock::new();
        let mut tasks = Tasks::new();
        clerk(&model, &sent, &clock).register(&mut tasks).unwrap();
        register_decided_runs(&mut tasks).unwrap();
        let mut office = Self {
            hub: MemoryHub::with_clock(Arc::new(clock.clone())),
            clock,
            tasks: Arc::new(tasks),
            worker: None,
            sent,
            model,
        };
        office.restart();
        office
    }

    fn restart(&mut self) {
        drop(self.worker.take());
        let worker = Worker::default().start_in_memory(&self.hub, Arc::clone(&self.tasks));
        self.worker = Some(worker.unwrap());
    }

    /// A program that knows only the name of the agent.
    fn agent(&self) -> RemoteAgent {
        let client = DurableClient::new(self.hub.clone())
            .with_clock(Arc::new(self.clock.clone()))
            .with_polling(Polling::every(Duration::from_millis(5), 2_000));
        client.agent("clerk").unwrap()
    }

    async fn start(&self, decisions: Decisions) -> DecidedHandle {
        let request = DurableRunRequest::new("go", "turn-1").unwrap();
        let started = self.agent().start_decided(&request, None, decisions).await;
        started.unwrap()
    }

    fn sent(&self) -> usize {
        self.sent.lock().unwrap().len()
    }
}

/// The status of a run that waits for a person, and is another one than `known`.
async fn waiting(run: &DecidedHandle, known: Option<&RunStatus>) -> RunStatus {
    let state = in_time(run.wait(known)).await.unwrap();
    let Some(DecidedState::Running(status)) = state else {
        panic!("the run waits for a person: {state:?}");
    };
    assert_eq!(status.phase, "waiting");
    status
}

fn yes(status: &RunStatus) -> Decision {
    let [request] = status.requests.as_slice() else {
        panic!("one open request");
    };
    Decision::approval(request.request_id.as_str(), true)
}

async fn end(run: &DecidedHandle, known: &RunStatus) -> (DecidedEnd, String) {
    match in_time(run.wait(Some(known))).await.unwrap() {
        Some(DecidedState::Ended(run)) => (run.end, run.answer.response.text()),
        other => panic!("the run ended: {other:?}"),
    }
}

#[tokio::test]
async fn a_client_starts_a_run_and_decides_after_a_restart_of_all_programs() {
    let mut office = Office::open(1);
    let run = office.start(Decisions::default()).await;
    let status = waiting(&run, None).await;
    assert_eq!(status.session, run.address().to_string());
    assert_eq!(status.turn, "turn-1");
    let address = run.address().clone();
    drop(run);
    office.restart();
    office.clock.advance(DAY * 5);
    let run = office.agent().decided_handle(address, "turn-1").unwrap();
    assert!(run.decide(&yes(&status)).await.unwrap());
    let done = (DecidedEnd::Answered, "done: sent".to_owned());
    assert_eq!(end(&run, &status).await, done);
    assert_eq!((office.sent(), office.model.calls()), (1, 2));
}

/// Two clicks on the button that starts the run, one of them after its end.
#[tokio::test]
async fn a_second_start_with_the_same_id_finds_the_first_run() {
    let office = Office::open(1);
    let session = office.agent().create_session();
    let request = DurableRunRequest::new("go", "turn-1").unwrap();
    let start = |request: DurableRunRequest, session: DurableSession| {
        let agent = office.agent();
        async move {
            let started = agent.start_decided(&request, Some(&session), Decisions::default());
            started.await.unwrap()
        }
    };
    let (first, second) = tokio::join!(
        start(request.clone(), session.clone()),
        start(request.clone(), session.clone())
    );
    assert_eq!(first.run_id(), second.run_id());
    let status = waiting(&second, None).await;
    assert!(first.decide(&yes(&status)).await.unwrap());
    end(&second, &status).await;
    let third = start(request, session).await;
    assert!(matches!(
        third.look().await.unwrap(),
        Some(DecidedState::Ended(_))
    ));
    assert_eq!((office.sent(), office.model.calls()), (1, 2));
}

#[tokio::test]
async fn a_decision_that_nobody_waits_for_says_so() {
    let office = Office::open(2);
    let run = office.start(Decisions::default()).await;
    let first = waiting(&run, None).await;
    assert!(
        !run.decide(&Decision::approval("other", true))
            .await
            .unwrap()
    );
    assert!(run.decide(&yes(&first)).await.unwrap());
    let second = waiting(&run, Some(&first)).await;
    assert!(!run.decide(&yes(&first)).await.unwrap());
    assert!(run.decide(&yes(&second)).await.unwrap());
    end(&run, &second).await;
    assert!(!run.decide(&yes(&second)).await.unwrap());
    assert_eq!(office.sent(), 2);
}

#[tokio::test]
async fn a_cancel_ends_the_run_and_a_second_one_is_no_error() {
    let office = Office::open(1);
    let run = office.start(Decisions::default()).await;
    let status = waiting(&run, None).await;
    run.cancel().await.unwrap();
    assert_eq!(end(&run, &status).await.0, DecidedEnd::Cancelled);
    run.cancel().await.unwrap();
    assert_eq!(end(&run, &status).await.0, DecidedEnd::Cancelled);
    assert_eq!((office.sent(), office.model.calls()), (0, 1));
}

#[tokio::test]
async fn the_time_of_the_caller_is_the_time_of_the_run() {
    let office = Office::open(1);
    let decisions = Decisions {
        wait: DAY,
        after: AfterWait::End,
    };
    let run = office.start(decisions).await;
    let status = waiting(&run, None).await;
    office.clock.advance(DAY + Duration::from_secs(1));
    assert_eq!(end(&run, &status).await.0, DecidedEnd::Expired);
}

/// The history of one instance must not grow without an end, so the run goes on in a new one. The id of the run stays.
#[tokio::test]
async fn a_very_long_run_loses_no_decision_and_no_cancel() {
    const ROUNDS: usize = 60;
    let office = Office::open(ROUNDS + 1);
    let run = office.start(Decisions::default()).await;
    let mut status = waiting(&run, None).await;
    for _ in 0..ROUNDS {
        assert!(run.decide(&yes(&status)).await.unwrap());
        // A double click must not count for the next request, also not in the next instance.
        run.decide(&yes(&status)).await.unwrap();
        status = waiting(&run, Some(&status)).await;
    }
    assert_eq!((office.sent(), office.model.calls()), (ROUNDS, ROUNDS + 1));
    run.cancel().await.unwrap();
    assert_eq!(end(&run, &status).await.0, DecidedEnd::Cancelled);
}

#[tokio::test]
async fn a_run_that_nobody_knows() {
    let office = Office::open(1);
    let address = AgentSessionId::random("clerk");
    let run = office.agent().decided_handle(address, "turn-1").unwrap();
    assert!(run.look().await.unwrap().is_none());
    let unknown = run.cancel().await.unwrap_err();
    assert_eq!(unknown.kind(), ErrorKind::InvalidValue);
    let unknown = run.decide(&Decision::approval("a", true)).await;
    assert_eq!(unknown.unwrap_err().kind(), ErrorKind::InvalidValue);
    let other = AgentSessionId::random("other");
    assert!(office.agent().decided_handle(other, "turn-1").is_err());
    assert!(run.run_id().len() < 100, "{}", run.run_id());
    assert!(!run.run_id().contains("turn-1"));
}

/// Somebody ends the instance in the dashboard of the scheduler.
#[tokio::test]
async fn a_run_that_the_scheduler_ended_has_no_answer() {
    let office = Office::open(1);
    let run = office.start(Decisions::default()).await;
    let status = waiting(&run, None).await;
    office.hub.terminate(run.run_id()).await.unwrap();
    let state = in_time(run.wait(Some(&status))).await.unwrap();
    let Some(DecidedState::Failed { phase, .. }) = state else {
        panic!("the run failed: {state:?}");
    };
    assert_eq!(phase, RunPhase::Terminated);
    run.cancel().await.unwrap();
}

/// A program of another version, or a person with a tool, can start the orchestration with anything.
#[tokio::test]
async fn a_start_that_cannot_be_read_fails_without_its_text() {
    let office = Office::open(1);
    for (id, input) in [
        ("a", json!(null)),
        ("b", json!({"session": "private", "request": {}})),
        (
            "c",
            json!({"session": "@dafx-clerk@k", "request": {"message": ["private"]}}),
        ),
    ] {
        let mut start = RunStart::new(id, "dafx-decided-run", Some(input));
        "1".clone_into(&mut start.version);
        office.hub.start(start).await.unwrap();
        let state = in_time(async {
            loop {
                let state = office.hub.run(id).await.unwrap().unwrap();
                if state.phase.is_final() {
                    break state;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let state = state.await;
        assert_eq!(state.phase, RunPhase::Failed, "{id}");
        let failure = state.failure.unwrap();
        assert!(!failure.message.contains("private"), "{}", failure.message);
    }
    assert_eq!(office.model.calls(), 0);
}
