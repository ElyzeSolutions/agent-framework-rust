//! A turn that stops at any place leaves a state that the next request understands.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Message;
use agent_framework_foundry_hosting::{
    HostedWorkflowRun, StoreError, StoreErrorKind, WorkflowConflict, WorkflowTurn,
};
use agent_framework_testkit::{FakeClient, in_time};
use agent_framework_workflows::AgentExecutor;

use crate::flows::{
    Host, after, again, answer, conflict, countdown, counting, finish, output, read, workflow,
};

fn add() -> WorkflowTurn {
    WorkflowTurn::input(1_i64)
}

/// Goes on with a turn after a restart.
async fn go_on(run: &mut HostedWorkflowRun) -> Vec<i64> {
    run.check_recovery().unwrap();
    run.claim().await.unwrap();
    let mut events = run.start(|run| run).await.unwrap();
    let outputs = read::<i64>(&mut events).await.unwrap();
    if !run.has_finished_answer() {
        run.stage(output(&outputs), None, None).await.unwrap();
    }
    run.commit(None).await.unwrap();
    outputs
}

#[tokio::test(start_paused = true)]
async fn a_stop_at_each_request_to_the_store_leaves_a_clear_state() {
    let (mut ends, mut place) = ([0; 3], 0);
    loop {
        let host = Host::new();
        let count = Arc::new(AtomicUsize::new(0));
        host.stores.hook(move |_| {
            let is_here = count.fetch_add(1, Ordering::SeqCst) == place;
            async move {
                if is_here {
                    std::future::pending::<()>().await;
                }
                Ok(())
            }
        });
        // The process stops where the store does not answer.
        let work = async {
            let mut run = host.prepare(countdown(), answer("one")).await?;
            finish::<i64>(&mut run, WorkflowTurn::input(1_i64)).await
        };
        let stopped = tokio::time::timeout(Duration::from_millis(100), Box::pin(work)).await;
        host.stores.unhook();
        if stopped.is_ok() {
            break;
        }
        if host.head("one").await.is_none() {
            // Nothing is taken. The caller can send the request again.
            let mut run = host.prepare(countdown(), answer("one")).await.unwrap();
            finish::<i64>(&mut run, add()).await.unwrap();
            ends[0] += 1;
        } else {
            match host.prepare(countdown(), again("one")).await {
                Ok(mut run) => {
                    go_on(&mut run).await;
                    ends[1] += 1;
                }
                Err(error) => {
                    let text = WorkflowConflict::find(&error).unwrap().message();
                    assert!(text.contains("fresh workflow lineage"), "{text}");
                    ends[2] += 1;
                    place += 1;
                    continue;
                }
            }
        }
        host.prepare(countdown(), after("two", "one"))
            .await
            .unwrap();
        place += 1;
    }
    assert!(ends.iter().all(|count| *count > 0), "{ends:?}");
}

/// Makes a turn whose answer is complete, and its conversation does not know it.
async fn stop_before_the_head(host: &Host) {
    let mut run = host.prepare(counting(), answer("one")).await.unwrap();
    run.check_turn(add()).await.unwrap();
    run.claim().await.unwrap();
    let mut events = run.start(|run| run).await.unwrap();
    read::<i64>(&mut events).await.unwrap();
    run.stage(output(&[1]), None, None).await.unwrap();
    host.stores.hook(|line| async move {
        if line.starts_with("replace lineage-") {
            return Err(StoreError::new(StoreErrorKind::Unavailable, "gone"));
        }
        Ok(())
    });
    run.commit(None).await.unwrap_err();
    // An abort may not take back an answer that is complete.
    run.abort().await.unwrap();
    host.stores.unhook();
    assert_eq!(host.record("one").await.unwrap()["status"], "completed");
    assert_eq!(host.head("one").await.unwrap()["response_id"], "one");
}

#[tokio::test]
async fn the_next_turn_closes_a_complete_answer() {
    let host = Host::new();
    Box::pin(stop_before_the_head(&host)).await;
    let mut next = host.prepare(counting(), after("two", "one")).await.unwrap();
    assert_eq!(finish::<i64>(&mut next, add()).await.unwrap(), [2]);
}

#[tokio::test]
async fn a_recovery_closes_a_complete_answer_and_runs_nothing() {
    let host = Host::new();
    Box::pin(stop_before_the_head(&host)).await;
    let mut run = host.prepare(counting(), again("one")).await.unwrap();
    assert!(run.has_finished_answer());
    assert_eq!(go_on(&mut run).await, [0_i64; 0]);
    assert!(host.head("one").await.unwrap()["response_id"].is_null());
    host.prepare(counting(), after("two", "one")).await.unwrap();
}

#[tokio::test]
async fn a_turn_that_lost_its_conversation_saves_nothing_more() {
    let host = Host::new();
    let mut old = host.prepare(countdown(), answer("one")).await.unwrap();
    old.check_turn(add()).await.unwrap();
    old.claim().await.unwrap();
    let mut events = old.start(|run| run).await.unwrap();
    crate::flows::read_round(&mut events).await;
    old.stage(output(&[1]), None, None).await.unwrap();

    // The service starts the request again on another machine, and the old one still runs.
    let mut new = host.prepare(countdown(), again("one")).await.unwrap();
    new.check_recovery().unwrap();
    new.claim().await.unwrap();
    let error = loop {
        match in_time(events.next()).await.unwrap() {
            Ok(_) => {}
            Err(error) => break error,
        }
    };
    assert!(WorkflowConflict::find(&error).is_some(), "{error}");
    let late = old.stage(output(&[1, 9]), None, None).await;
    assert!(conflict(late).contains("Another request"));
    old.abort().await.unwrap_err();
    let mut events = new.start(|run| run).await.unwrap();
    assert_eq!(read::<i64>(&mut events).await.unwrap(), [0]);
    new.stage(output(&[1, 0]), None, None).await.unwrap();
    new.commit(None).await.unwrap();
}

#[tokio::test]
async fn one_agent_in_two_workflows_keeps_two_conversations_apart() {
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone()).name("model").build();
    let agent = Arc::new(agent.unwrap());
    let make = || {
        let agent = Arc::<ChatAgent>::clone(&agent);
        workflow(&AgentExecutor::new(agent).build().unwrap())
    };
    let host = Host::new();
    for (id, text) in [("one", "secret of one"), ("other", "hello")] {
        let mut run = host.prepare(make(), answer(id)).await.unwrap();
        let turn = WorkflowTurn::input(vec![Message::user(text)]);
        finish::<serde_json::Value>(&mut run, turn).await.unwrap();
    }
    let mut run = host.prepare(make(), after("two", "one")).await.unwrap();
    let turn = WorkflowTurn::input(vec![Message::user("and now?")]);
    finish::<serde_json::Value>(&mut run, turn).await.unwrap();
    let texts: Vec<String> = client
        .requests()
        .iter()
        .map(|request| format!("{:?}", request.messages))
        .collect();
    assert!(!texts[1].contains("secret of one"));
    assert!(texts[2].contains("secret of one") && !texts[2].contains("hello"));
}
