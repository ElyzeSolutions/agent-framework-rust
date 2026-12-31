//! When the service learns, and how it counts.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_cosmos::{
    Cadence, Environment, MemoryClient, MemoryJob, MemoryProcessor, MemoryStep, MemoryStore,
};
use serde_json::{Value, json};

use super::{store, turn};
use crate::support::{Fake, Seen, Trouble};

#[derive(Default)]
struct Notes {
    jobs: Mutex<Vec<MemoryJob>>,
    is_broken: bool,
    slow: Duration,
}

impl MemoryProcessor for Notes {
    fn run<'a>(&'a self, job: &'a MemoryJob) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            tokio::time::sleep(self.slow).await;
            self.jobs.lock().unwrap().push(job.clone());
            if self.is_broken {
                return Err(Error::new(ErrorKind::Integration, "no model"));
            }
            Ok(())
        })
    }
}

impl Notes {
    fn steps(&self) -> Vec<MemoryStep> {
        self.jobs
            .lock()
            .unwrap()
            .drain(..)
            .map(|job| job.step)
            .collect()
    }
}

async fn learner(fake: &Fake, notes: &Arc<Notes>, cadence: Cadence) -> MemoryStore {
    let processor: Arc<Notes> = Arc::clone(notes);
    let store = store(fake).await;
    store.with_processor(processor).with_cadence(cadence)
}

fn cadence(facts: u32, dedup: u32, thread: u32, user: u32, episodes: u32) -> Cadence {
    Cadence {
        fact_extraction_every_n: Some(facts),
        dedup_every_n: Some(dedup),
        dedup_pool_size: Some(9),
        thread_summary_every_n: Some(thread),
        user_summary_every_n: Some(user),
        episode_eval_every_n: Some(episodes),
    }
}

fn counter(fake: &Fake, id: &str) -> Value {
    let all = fake.documents("counter").into_iter();
    all.filter(|counter| counter["id"] == id)
        .map(|counter| counter["count"].clone())
        .collect()
}

#[tokio::test]
async fn each_step_runs_at_its_turn() {
    use MemoryStep::{
        ExtractEpisodes, ExtractMemories, Reconcile, SummarizeThread, SummarizeUser,
        SynthesizeProcedures,
    };
    let fake = Fake::new();
    let notes = Arc::new(Notes::default());
    let store = learner(&fake, &notes, cadence(1, 2, 3, 4, 2)).await;
    let mut steps = Vec::new();
    // The person has two conversations.
    for thread in ["t1", "t1", "t1", "t2"] {
        store.add_turn(&turn("ann", thread, "Hello")).await.unwrap();
        store.flush().await;
        steps.push(notes.steps());
    }
    let expected = [
        vec![ExtractMemories],
        vec![
            ExtractMemories,
            Reconcile,
            SynthesizeProcedures,
            ExtractEpisodes,
        ],
        vec![ExtractMemories, SummarizeThread],
        vec![ExtractMemories, SummarizeUser],
    ];
    assert_eq!(steps, expected);
    assert_eq!(counter(&fake, "thread:ann:t1"), json!([3]));
    assert_eq!(counter(&fake, "thread:ann:t2"), json!([1]));
    assert_eq!(counter(&fake, "user:ann"), json!([4]));
}

#[tokio::test]
async fn the_environment_and_zero_change_the_cadence() {
    let fake = Fake::new();
    let notes = Arc::new(Notes::default());
    let environment = Environment::empty().with("FACT_EXTRACTION_EVERY_N", "1");
    let store = learner(&fake, &notes, Cadence::default()).await;
    let store = store.with_environment(environment);
    store.add_turn(&turn("ann", "t1", "Hello")).await.unwrap();
    store.flush().await;
    assert_eq!(notes.steps(), [MemoryStep::ExtractMemories]);

    let fake = Fake::new();
    let store = learner(&fake, &notes, cadence(0, 1, 0, 0, 0)).await;
    store.add_turn(&turn("ann", "t1", "Hello")).await.unwrap();
    store.flush().await;
    assert_eq!(notes.steps(), []);
    assert_eq!(fake.documents("counter").len(), 0);
}

#[tokio::test]
async fn a_job_says_what_to_do_and_an_error_stops_nothing() {
    let fake = Fake::new();
    let notes = Arc::new(Notes {
        is_broken: true,
        ..Notes::default()
    });
    let store = learner(&fake, &notes, cadence(1, 0, 1, 1, 0)).await;
    store.use_prompts("/prompts".as_ref());
    store.add_turn(&turn("ann", "t1", "Hello")).await.unwrap();
    store.flush().await;
    let jobs = notes.jobs.lock().unwrap().clone();
    let steps: Vec<_> = jobs.iter().map(|job| job.step).collect();
    let expected = [
        MemoryStep::ExtractMemories,
        MemoryStep::SummarizeThread,
        MemoryStep::SummarizeUser,
    ];
    assert_eq!(steps, expected);
    assert_eq!(
        (jobs[0].user_id.as_str(), jobs[0].thread_id.as_str()),
        ("ann", "t1")
    );
    assert_eq!(jobs[0].pool_size, 9);
    assert_eq!(jobs[0].prompts.as_deref(), Some("/prompts".as_ref()));
}

/// Learning does not hold up a turn, and waiting for it does not stop it.
#[tokio::test(start_paused = true)]
async fn flush_waits_for_the_work_in_the_background() {
    let fake = Fake::new();
    let slow = Duration::from_secs(5);
    let notes = Arc::new(Notes {
        slow,
        ..Notes::default()
    });
    let store = learner(&fake, &notes, cadence(1, 0, 0, 0, 0)).await;
    let start = tokio::time::Instant::now();
    store.add_turn(&turn("ann", "t1", "Hello")).await.unwrap();
    assert!(start.elapsed() < slow);
    // The first one gives up early.
    let early = tokio::time::timeout(Duration::from_secs(1), store.flush()).await;
    early.unwrap_err();
    tokio::join!(store.flush(), store.flush());
    assert_eq!(notes.steps(), [MemoryStep::ExtractMemories]);
}

#[tokio::test(start_paused = true)]
async fn many_turns_at_once_are_all_counted() {
    let fake = Fake::new();
    let notes = Arc::new(Notes::default());
    let store = learner(&fake, &notes, cadence(1, 0, 0, 0, 0)).await;
    let turn = turn("ann", "t1", "Hello");
    let turns = (0..6).map(|_| store.add_turn(&turn));
    for result in futures_util::future::join_all(turns).await {
        result.unwrap();
    }
    store.flush().await;
    assert_eq!(counter(&fake, "thread:ann:t1"), json!([6]));
    assert_eq!(notes.steps().len(), 6);
}

#[tokio::test(start_paused = true)]
async fn a_lost_answer_counts_a_turn_once() {
    fn is_counter(seen: &Seen) -> bool {
        seen.is_batch() && seen.path.contains("/counter/")
    }
    for before in [0, 1] {
        for trouble in [Trouble::LostAnswer, Trouble::LostRequest] {
            let fake = Fake::new();
            let notes = Arc::new(Notes::default());
            let store = learner(&fake, &notes, cadence(1, 0, 0, 0, 0)).await;
            for _ in 0..before {
                store.add_turn(&turn("ann", "t1", "Hello")).await.unwrap();
                store.flush().await;
            }
            fake.trouble(is_counter, trouble);
            store.add_turn(&turn("ann", "t1", "Hello")).await.unwrap();
            store.flush().await;
            assert_eq!(counter(&fake, "thread:ann:t1"), json!([before + 1]));
            assert_eq!(notes.steps().len(), before + 1);
        }
    }
}

/// The processor that runs outside keeps its own fields in the counter.
#[tokio::test]
async fn a_counter_of_the_toolkit_keeps_its_fields() {
    let fake = Fake::new();
    let notes = Arc::new(Notes::default());
    let store = learner(&fake, &notes, cadence(1, 0, 0, 0, 0)).await;
    let old = json!({
        "id": "thread:ann:t1", "user_id": "ann", "thread_id": "t1", "count": 4,
        "last_batch_lsn": 77, "last_batch_old_count": 3, "created_at": "2026-01-01T00:00:00+00:00",
        "last_owner": "function",
    });
    fake.put("counter", old);
    store.add_turn(&turn("ann", "t1", "Hello")).await.unwrap();
    store.flush().await;
    let new = fake.documents("counter").remove(0);
    assert_eq!(new["count"], 5);
    assert_eq!(
        (&new["last_batch_lsn"], &new["last_batch_old_count"]),
        (&json!(77), &json!(3))
    );
    assert_eq!(new["created_at"], "2026-01-01T00:00:00+00:00");
    assert_eq!(new["last_owner"], "inprocess");
}
