//! The source that keeps an answer.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Clock};
use agent_framework_skills::{CachingSkillsSource, Skill, SkillsSource, SkillsSourceContext};
use tokio::sync::Notify;

use super::super::support::{asks, skill};
use super::{Counting, is_same, names};

fn counting() -> Counting {
    Counting::new(skill("skill-a", "A", "body"))
}

/// A clock that stands still until a test moves it.
pub struct TestClock(Mutex<Instant>);

impl TestClock {
    pub fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(Instant::now())))
    }

    pub fn move_on(&self, seconds: u64) {
        *self.0.lock().unwrap() += Duration::from_secs(seconds);
    }
}

impl Clock for TestClock {
    fn now(&self) -> Instant {
        *self.0.lock().unwrap()
    }

    fn wall(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH
    }
}

/// Fails at one question and answers all others.
struct Flaky {
    fails_at: usize,
    asked: Arc<AtomicUsize>,
}

impl SkillsSource for Flaky {
    fn skills<'a>(
        &'a self,
        _: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        let asked = self.asked.fetch_add(1, Ordering::Relaxed) + 1;
        let answer = if asked == self.fails_at {
            Err(Error::new(ErrorKind::Other, "transient failure"))
        } else {
            Ok(vec![skill("skill-a", "A", "body").into()])
        };
        Box::pin(std::future::ready(answer))
    }
}

mod test_skills_source {
    use super::*;

    #[tokio::test]
    async fn test_caching_source_caches_inner_results() {
        let inner = counting();
        let cached = CachingSkillsSource::new(inner.clone());
        let first = cached.skills(&asks("test-agent")).await.unwrap();
        let second = cached.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(inner.asked(), 1);
        assert!(is_same(&first, &second));
        assert_eq!(names(&first), ["skill-a"]);
    }

    #[tokio::test]
    async fn test_caching_source_retries_after_failure() {
        let asked = Arc::default();
        let cached = CachingSkillsSource::new(Flaky {
            fails_at: 1,
            asked: Arc::clone(&asked),
        });
        let Err(error) = cached.skills(&asks("test-agent")).await else {
            panic!("the first question fails");
        };
        assert_eq!(error.message(), "transient failure");
        let skills = cached.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(asked.load(Ordering::Relaxed), 2);
        assert_eq!(names(&skills), ["skill-a"]);
    }

    #[tokio::test]
    async fn test_caching_source_shares_single_inflight_fetch() {
        /// Answers when the test says so.
        struct Slow {
            inner: Counting,
            started: Arc<Notify>,
            release: Arc<Notify>,
        }

        impl SkillsSource for Slow {
            fn skills<'a>(
                &'a self,
                context: &'a SkillsSourceContext,
            ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
                Box::pin(async move {
                    self.started.notify_one();
                    self.release.notified().await;
                    self.inner.skills(context).await
                })
            }
        }

        let inner = counting();
        let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let cached = Arc::new(CachingSkillsSource::new(Slow {
            inner: inner.clone(),
            started: Arc::clone(&started),
            release: Arc::clone(&release),
        }));
        let ask = || {
            let cached = Arc::clone(&cached);
            tokio::spawn(async move { cached.skills(&asks("test-agent")).await.unwrap() })
        };
        let first = ask();
        started.notified().await;
        let second = ask();
        release.notify_one();
        let both = async { (first.await.unwrap(), second.await.unwrap()) };
        let limit = Duration::from_secs(5);
        let (first, second) = tokio::time::timeout(limit, both).await.unwrap();
        assert_eq!(inner.asked(), 1);
        assert!(is_same(&first, &second));
    }
}

mod test_skills_source_context {
    use super::*;

    #[tokio::test]
    async fn test_caching_shared_bucket_by_default() {
        let inner = counting();
        let cached = CachingSkillsSource::new(inner.clone());
        let first = cached.skills(&asks("agent-x")).await.unwrap();
        let second = cached.skills(&asks("agent-y")).await.unwrap();
        assert_eq!(inner.asked(), 1);
        assert!(is_same(&first, &second));
    }

    #[tokio::test]
    async fn test_caching_isolation_key_separates_buckets() {
        let inner = counting();
        let cached = CachingSkillsSource::new(inner.clone())
            .with_key(|context| context.agent.name.as_deref().map(str::to_owned));
        let first_x = cached.skills(&asks("agent-x")).await.unwrap();
        let first_y = cached.skills(&asks("agent-y")).await.unwrap();
        let second_x = cached.skills(&asks("agent-x")).await.unwrap();
        assert_eq!(inner.asked(), 2);
        assert!(is_same(&first_x, &second_x));
        assert!(!is_same(&first_x, &first_y));
    }

    #[tokio::test]
    async fn test_caching_isolation_key_none_uses_shared_bucket() {
        let inner = counting();
        let cached = CachingSkillsSource::new(inner.clone()).with_key(|_| None);
        cached.skills(&asks("agent-x")).await.unwrap();
        cached.skills(&asks("agent-y")).await.unwrap();
        assert_eq!(inner.asked(), 1);
    }

    /// A cache on a test clock, with the limit in seconds.
    fn timed(limit: Option<u64>) -> (Counting, Arc<TestClock>, CachingSkillsSource<Counting>) {
        let (inner, clock) = (counting(), TestClock::new());
        let shared = Arc::clone(&clock) as Arc<dyn Clock>;
        let mut cached = CachingSkillsSource::new(inner.clone()).with_clock(shared);
        if let Some(limit) = limit {
            cached = cached.with_refresh_interval(Duration::from_secs(limit));
        }
        (inner, clock, cached)
    }

    /// Asks two times, with this time between, and says if both lists are the same one.
    async fn is_kept(limit: Option<u64>, seconds: u64) -> bool {
        let (inner, clock, cached) = timed(limit);
        let first = cached.skills(&asks("test-agent")).await.unwrap();
        clock.move_on(seconds);
        let second = cached.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(names(&second), ["skill-a"]);
        let is_kept = is_same(&first, &second);
        assert_eq!(inner.asked(), if is_kept { 1 } else { 2 });
        is_kept
    }

    #[tokio::test]
    async fn test_refresh_interval_none_never_expires() {
        assert!(is_kept(None, 10_000).await);
    }

    #[tokio::test]
    async fn test_refresh_interval_serves_cache_within_interval() {
        assert!(is_kept(Some(60), 59).await);
    }

    #[tokio::test]
    async fn test_refresh_interval_refetches_after_expiry() {
        assert!(!is_kept(Some(60), 60).await);
    }

    #[tokio::test]
    async fn test_refresh_interval_zero_always_refetches() {
        assert!(!is_kept(Some(0), 0).await);
    }

    #[tokio::test]
    async fn test_refresh_interval_failed_refresh_retries() {
        let (asked, clock) = (Arc::default(), TestClock::new());
        let cached = CachingSkillsSource::new(Flaky {
            fails_at: 2,
            asked: Arc::clone(&asked),
        })
        .with_clock(Arc::clone(&clock) as Arc<dyn Clock>)
        .with_refresh_interval(Duration::from_secs(60));
        cached.skills(&asks("test-agent")).await.unwrap();
        clock.move_on(60);
        assert!(cached.skills(&asks("test-agent")).await.is_err());
        let skills = cached.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(asked.load(Ordering::Relaxed), 3);
        assert_eq!(names(&skills), ["skill-a"]);
    }
}
