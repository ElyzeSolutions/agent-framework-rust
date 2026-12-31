//! `CachingAgentSkillsSourceTests`: the cache when callers go away.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_skills::{CachingSkillsSource, Skill, SkillsSource, SkillsSourceContext};
use agent_framework_testkit::in_time;
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

use crate::support::skill;

/// What a test sees of the inner source.
struct Seen {
    calls: AtomicUsize,
    /// Loads that somebody dropped before their end.
    dropped: AtomicUsize,
    started: Semaphore,
    /// Each load takes one place.
    gate: Semaphore,
}

/// A source that waits for its gate.
struct Delayed(Arc<Seen>);

/// Counts a load that did not end.
struct Load<'a> {
    seen: &'a Seen,
    has_ended: bool,
}

impl Drop for Load<'_> {
    fn drop(&mut self) {
        if !self.has_ended {
            self.seen.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl SkillsSource for Delayed {
    fn skills<'a>(
        &'a self,
        _: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        Box::pin(async move {
            self.0.calls.fetch_add(1, Ordering::Relaxed);
            let mut load = Load {
                seen: &self.0,
                has_ended: false,
            };
            self.0.started.add_permits(1);
            self.0.gate.acquire().await.unwrap().forget();
            load.has_ended = true;
            Ok(vec![skill("skill-a").into()])
        })
    }
}

type Cached = Arc<CachingSkillsSource<Delayed>>;

fn cached() -> (Cached, Arc<Seen>) {
    let seen = Arc::new(Seen {
        calls: AtomicUsize::new(0),
        dropped: AtomicUsize::new(0),
        started: Semaphore::new(0),
        gate: Semaphore::new(0),
    });
    let source = CachingSkillsSource::new(Delayed(Arc::clone(&seen)));
    (Arc::new(source), seen)
}

/// A caller of its own. It has asked when this returns.
async fn ask(cached: &Cached) -> JoinHandle<Vec<String>> {
    let cached = Arc::clone(cached);
    let caller = tokio::spawn(async move {
        let skills = cached.skills(&SkillsSourceContext::default()).await;
        let skills = skills.unwrap();
        let names = skills
            .iter()
            .map(|skill| skill.frontmatter().name().to_owned());
        names.collect()
    });
    // The test has one thread, so the caller now runs until it waits.
    tokio::task::yield_now().await;
    caller
}

/// The caller goes away.
async fn cancel(caller: JoinHandle<Vec<String>>) {
    caller.abort();
    assert!(in_time(caller).await.unwrap_err().is_cancelled());
}

impl Seen {
    async fn start(&self) {
        in_time(self.started.acquire()).await.unwrap().forget();
    }

    fn counts(&self) -> (usize, usize) {
        let calls = self.calls.load(Ordering::Relaxed);
        (calls, self.dropped.load(Ordering::Relaxed))
    }
}

#[tokio::test]
async fn get_skills_async_single_caller_cancels_inner_source_is_cancelled_async() {
    let (cached, seen) = cached();
    let caller = ask(&cached).await;
    seen.start().await;
    cancel(caller).await;
    assert_eq!(seen.counts(), (1, 1));
}

#[tokio::test]
async fn get_skills_async_all_callers_cancel_inner_source_is_cancelled_async() {
    let (cached, seen) = cached();
    let first = ask(&cached).await;
    let second = ask(&cached).await;
    seen.start().await;
    // The one that waits goes first, so it never starts a load.
    cancel(second).await;
    cancel(first).await;
    assert_eq!(seen.counts(), (1, 1));
}

#[tokio::test]
async fn get_skills_async_first_caller_cancels_other_caller_still_gets_result_async() {
    let (cached, seen) = cached();
    let first = ask(&cached).await;
    seen.start().await;
    let second = ask(&cached).await;
    cancel(first).await;
    seen.gate.add_permits(1);
    assert_eq!(in_time(second).await.unwrap(), ["skill-a"]);
    assert_eq!(seen.counts(), (2, 1));
}

#[tokio::test]
async fn get_skills_async_cancelled_caller_does_not_poison_subsequent_call_async() {
    let (cached, seen) = cached();
    let first = ask(&cached).await;
    seen.start().await;
    cancel(first).await;
    seen.gate.add_permits(1);
    assert_eq!(in_time(ask(&cached).await).await.unwrap(), ["skill-a"]);
    assert_eq!(seen.counts(), (2, 1));
}

#[tokio::test]
async fn get_skills_async_empty_string_isolation_key_isolated_from_shared_cache_async() {
    let key: Arc<Mutex<Option<String>>> = Arc::default();
    let (_, seen) = cached();
    seen.gate.add_permits(4);
    let selected = Arc::clone(&key);
    let cached = CachingSkillsSource::new(Delayed(Arc::clone(&seen)))
        .with_key(move |_| selected.lock().unwrap().clone());
    let context = SkillsSourceContext::default();
    cached.skills(&context).await.unwrap();
    *key.lock().unwrap() = Some(String::new());
    cached.skills(&context).await.unwrap();
    assert_eq!(seen.counts().0, 2);
    // Each of the two entries stays.
    *key.lock().unwrap() = None;
    cached.skills(&context).await.unwrap();
    assert_eq!(seen.counts().0, 2);
}
