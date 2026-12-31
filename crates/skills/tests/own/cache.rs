//! The cache of a source, when callers go away.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_skills::{CachingSkillsSource, Skill, SkillsSource, SkillsSourceContext};
use tokio::sync::Notify;

use crate::skill;

/// The first question never gets an answer.
#[derive(Default)]
struct FirstHangs {
    asked: AtomicUsize,
    started: Arc<Notify>,
}

impl SkillsSource for FirstHangs {
    fn skills<'a>(
        &'a self,
        _: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        Box::pin(async move {
            if self.asked.fetch_add(1, Ordering::Relaxed) == 0 {
                self.started.notify_one();
                std::future::pending::<()>().await;
            }
            Ok(vec![skill("a", "A.", "Body").into()])
        })
    }
}

#[tokio::test]
async fn a_caller_that_waits_goes_on_when_the_first_one_goes_away() {
    let source = FirstHangs::default();
    let started = Arc::clone(&source.started);
    let cached = Arc::new(CachingSkillsSource::new(source));
    let ask = || {
        let cached = Arc::clone(&cached);
        tokio::spawn(async move { cached.skills(&SkillsSourceContext::default()).await })
    };
    let first = ask();
    started.notified().await;
    let second = ask();
    tokio::task::yield_now().await;
    first.abort();
    let skills = tokio::time::timeout(Duration::from_secs(5), second).await;
    assert_eq!(skills.unwrap().unwrap().unwrap().len(), 1);
}

/// Counts the questions.
#[derive(Default)]
struct Counting(Arc<AtomicUsize>);

impl SkillsSource for Counting {
    fn skills<'a>(
        &'a self,
        _: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Box::pin(std::future::ready(Ok(Vec::new())))
    }
}

#[tokio::test]
async fn an_empty_key_is_not_the_shared_key() {
    let asked = Arc::default();
    let cached = CachingSkillsSource::new(Counting(Arc::clone(&asked)))
        .with_key(|context| context.session.is_none().then(String::new));
    let mut context = SkillsSourceContext::default();
    cached.skills(&context).await.unwrap();
    context.session = Some(agent_framework_core::Session::new());
    cached.skills(&context).await.unwrap();
    assert_eq!(asked.load(Ordering::Relaxed), 2);
}
