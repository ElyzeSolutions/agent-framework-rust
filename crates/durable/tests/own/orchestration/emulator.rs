//! The same on the emulator of the Durable Task Scheduler. It has its own rules for events, long runs and parallel calls.

use agent_framework_durable::client::{DecidedHandle, DecidedState};
use agent_framework_durable::orchestration::{AgentCall, ask_all, register_decided_runs};
use agent_framework_durable::{DurableClient, DurableRunRequest, Polling, Scheduler};

use super::*;

async fn news(run: &DecidedHandle, known: Option<&RunStatus>) -> DecidedState {
    let state = tokio::time::timeout(Duration::from_mins(1), run.wait(known));
    state.await.unwrap().unwrap().unwrap()
}

/// Two runs of the clerk at the same time.
fn twice(context: &mut Orchestration<'_, '_>, _: Value) -> anyhow::Result<Value> {
    let agent = OrchestratedAgent::new("clerk")?;
    let mut calls = Vec::new();
    for _ in 0..2 {
        let session = agent.create_session(context)?;
        let request = agent.request(context, &[Message::user("go")], ChatOptions::default())?;
        calls.push(AgentCall::new(agent.clone(), request, session));
    }
    let answers = ask_all(context, &calls)?;
    let open = |one: &agent_framework_durable::RunAnswer| {
        let requests = one.response.user_input_requests();
        requests.count()
    };
    Ok(json!(answers.iter().map(open).collect::<Vec<_>>()))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an emulator of the Durable Task Scheduler; set DTS_EMULATOR_PORT"]
async fn a_long_run_with_decisions_and_two_agents_at_once_on_the_emulator() {
    /// More than the turns of one instance.
    const ROUNDS: usize = 53;
    let _alone = crate::backend::emulator::HUB.lock().await;
    let port = std::env::var("DTS_EMULATOR_PORT").unwrap().parse().unwrap();
    let scheduler = Scheduler::emulator(port, "default").await.unwrap();
    let (model, sent) = (model(ROUNDS), Arc::<Mutex<Vec<Value>>>::default());
    let clock = ManualClock::new();
    let mut tasks = Tasks::new();
    clerk(&model, &sent, &clock).register(&mut tasks).unwrap();
    register_decided_runs(&mut tasks).unwrap();
    tasks.orchestration("twice", "", [], twice).unwrap();
    let tasks = Arc::new(tasks);
    let worker = Worker::default().start(&scheduler, Arc::clone(&tasks));
    let mut worker = worker.unwrap();

    let polling = Polling::every(Duration::from_millis(20), 3_000);
    let client = DurableClient::new(scheduler.clone()).with_polling(polling);
    let agent = client.agent("clerk").unwrap();
    let request = DurableRunRequest::new("go", "turn-1").unwrap();
    let session = agent.create_session();
    let start = || agent.start_decided(&request, Some(&session), Decisions::default());
    let run = start().await.unwrap();
    let mut known = None;
    let mut rounds = 0;
    let end = loop {
        match news(&run, known.as_ref()).await {
            DecidedState::Running(status) => {
                let yes = Decision::approval(status.requests[0].request_id.as_str(), true);
                assert!(run.decide(&yes).await.unwrap());
                rounds += 1;
                if rounds == 10 {
                    worker.stop().await.unwrap();
                    let again = Worker::default().start(&scheduler, Arc::clone(&tasks));
                    worker = again.unwrap();
                }
                known = Some(status);
            }
            DecidedState::Ended(run) => break run,
            other => panic!("the run ended: {other:?}"),
        }
    };
    assert_eq!(end.end, DecidedEnd::Answered);
    assert_eq!(end.answer.response.text(), "done: sent");
    let counts = (rounds, sent.lock().unwrap().len(), model.calls());
    assert_eq!(counts, (ROUNDS, ROUNDS, ROUNDS + 1));
    let again = start().await.unwrap();
    assert!(matches!(
        again.look().await.unwrap(),
        Some(DecidedState::Ended(_))
    ));

    let id = format!("twice-{}", session.address().unwrap().unwrap().key);
    let start = RunStart::new(id.as_str(), "twice", None);
    scheduler.start(start).await.unwrap();
    let output = tokio::time::timeout(Duration::from_mins(1), async {
        loop {
            let state = scheduler.run(&id).await.unwrap().unwrap();
            if state.phase.is_final() {
                assert_eq!(state.phase, RunPhase::Completed, "{:?}", state.failure);
                break state.output;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    assert_eq!(output.await.unwrap(), Some(json!([1, 1])));
    worker.stop().await.unwrap();
}
