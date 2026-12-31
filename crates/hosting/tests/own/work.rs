use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::{RunRequest, StopToken};
use agent_framework_hosting::{AgentState, Owner, Work};
use agent_framework_testkit::{Act, ScriptedAgent, agent_update, in_time, text_updates};
use futures_util::StreamExt as _;

#[tokio::test]
async fn a_reader_that_goes_away_stops_the_run_and_the_session_is_saved() {
    let agent = ScriptedAgent::new(Act::Wait(text_updates("m", &["half"])));
    let state = AgentState::new(agent.clone());
    let key = state.key(&Owner::new("ana").unwrap(), "chat").unwrap();
    let stop = StopToken::new();
    let (of_run, of_work, of_key) = (stop.clone(), state.clone(), key.clone());

    let mut work = Work::start(stop, |out| async move {
        let session = of_work.open(&of_key, &of_run).await.unwrap();
        let agent = of_work.agent().await.unwrap();
        let end = session
            .run(
                &*agent,
                RunRequest::new("hi"),
                &of_run,
                async |mut stream| {
                    while let Some(update) = stream.next().await {
                        out.send(update?.text()).await;
                    }
                    stream.finish().await
                },
            )
            .await;
        assert!(end.is_err());
    });
    assert_eq!(in_time(work.next()).await.unwrap().unwrap(), "half");
    drop(work);

    agent.until_open(0).await;
    let session = in_time(state.open_known(&key, &StopToken::new())).await;
    let session = session.unwrap().unwrap();
    assert_eq!(session.session().get("runs").unwrap(), Some(1_u64));
}

#[tokio::test]
async fn a_slow_reader_holds_the_work_back() {
    let made = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&made);
    let mut work = Work::start(StopToken::new(), |out| async move {
        for at in 0..1000 {
            out.send(at).await;
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });

    assert_eq!(work.next().await.unwrap().unwrap(), 0);
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(made.load(Ordering::SeqCst) < 30);
    let rest = in_time(work.count()).await;
    assert_eq!(rest, 999);
}

#[tokio::test]
async fn work_that_panics_ends_with_an_error() {
    let agent = ScriptedAgent::new(Act::Panic);
    let mut work = Work::start(StopToken::new(), |out| async move {
        out.send("first").await;
        let stream = agent_framework_core::Agent::respond(&agent, RunRequest::new("hi"));
        let _ = stream.finish().await;
    });

    assert_eq!(in_time(work.next()).await.unwrap().unwrap(), "first");
    assert!(in_time(work.next()).await.unwrap().is_err());
    assert!(work.next().await.is_none());
    // The fakes of this crate make updates of the assistant.
    assert_eq!(agent_update(None, Vec::new()).contents.len(), 0);
}
