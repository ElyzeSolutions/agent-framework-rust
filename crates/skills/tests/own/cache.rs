//! The cache of a source, when callers go away.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_skills::{
    AggregatingSkillsSource, CachingSkillsSource, DeduplicatingSkillsSource, FilteringSkillsSource,
    InMemorySkillsSource, Skill, SkillsCacheLimits, SkillsSource, SkillsSourceContext,
};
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

/// A list for the person in the session id. It writes down who asked.
struct OfPerson {
    is_personal: bool,
    /// The bytes of the text of each skill.
    bytes: usize,
    asked: Arc<Mutex<Vec<String>>>,
}

impl SkillsSource for OfPerson {
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        let person = person(context);
        self.asked.lock().unwrap().push(person.clone());
        let skill = skill("a", &format!("For {person}."), &"x".repeat(self.bytes));
        Box::pin(std::future::ready(Ok(vec![skill.into()])))
    }

    fn is_personal(&self) -> bool {
        self.is_personal
    }
}

fn person(context: &SkillsSourceContext) -> String {
    let session = context.session.as_ref().unwrap();
    session.id().to_owned()
}

fn run_of(person: &str) -> SkillsSourceContext {
    SkillsSourceContext {
        session: Some(agent_framework_core::Session::with_id(person)),
        ..SkillsSourceContext::default()
    }
}

type Asked = Arc<Mutex<Vec<String>>>;

fn of_person(is_personal: bool, bytes: usize) -> (OfPerson, Asked) {
    let asked = Asked::default();
    let source = OfPerson {
        is_personal,
        bytes,
        asked: Arc::clone(&asked),
    };
    (source, asked)
}

/// Each person asks in this order. The result has the persons whose question went to the source.
async fn ask(
    cached: &CachingSkillsSource<OfPerson>,
    asked: &Asked,
    persons: &[&str],
) -> Vec<String> {
    asked.lock().unwrap().clear();
    for person in persons {
        let skills = cached.skills(&run_of(person)).await.unwrap();
        let expected = format!("For {person}.");
        assert_eq!(skills[0].frontmatter().description(), expected);
    }
    asked.lock().unwrap().clone()
}

/// A cache with a key for each person.
fn limited(bytes: usize, limits: SkillsCacheLimits) -> (CachingSkillsSource<OfPerson>, Asked) {
    let (source, asked) = of_person(true, bytes);
    let cached = CachingSkillsSource::new(source);
    let cached = cached.with_key(|context| Some(person(context)));
    (cached.with_limits(limits), asked)
}

#[tokio::test]
async fn one_person_never_gets_the_skills_of_another_one() {
    // The program forgot the key, or has none for this run.
    let (source, asked) = of_person(true, 1);
    let without = CachingSkillsSource::new(source);
    assert_eq!(ask(&without, &asked, &["ann", "ben"]).await, ["ann", "ben"]);
    let (source, asked) = of_person(true, 1);
    let no_id = CachingSkillsSource::new(source).with_key(|_| None);
    assert_eq!(ask(&no_id, &asked, &["ann", "ben"]).await, ["ann", "ben"]);

    let (with_key, asked) = limited(1, SkillsCacheLimits::default());
    let persons = ["ann", "ben", "ann", "ben"];
    assert_eq!(ask(&with_key, &asked, &persons).await, ["ann", "ben"]);
}

#[tokio::test]
async fn a_source_for_all_persons_is_shared_without_a_key() {
    let (source, asked) = of_person(false, 1);
    let cached = CachingSkillsSource::new(source);
    for person in ["ann", "ben"] {
        cached.skills(&run_of(person)).await.unwrap();
    }
    assert_eq!(*asked.lock().unwrap(), ["ann"]);
}

#[test]
fn a_source_around_a_personal_one_is_personal() {
    for expected in [true, false] {
        let source = || of_person(expected, 1).0;
        let shared: Arc<dyn SkillsSource> = Arc::new(source());
        assert_eq!(shared.is_personal(), expected);
        assert_eq!(CachingSkillsSource::new(source()).is_personal(), expected);
        let unique = DeduplicatingSkillsSource::new(source());
        assert_eq!(unique.is_personal(), expected);
        let some = FilteringSkillsSource::new(source(), |_, _| true);
        assert_eq!(some.is_personal(), expected);
        let all = AggregatingSkillsSource::new()
            .with(InMemorySkillsSource::new([skill("b", "B.", "Body")]))
            .with(source());
        assert_eq!(all.is_personal(), expected);
    }
}

#[tokio::test]
async fn the_longest_unused_list_goes_first() {
    // A list with one skill has two entries, and more than 1000 bytes.
    let entries = SkillsCacheLimits {
        bytes: None,
        entries: Some(5),
    };
    let bytes = SkillsCacheLimits {
        bytes: Some(2500),
        entries: None,
    };
    for limits in [entries, bytes] {
        let (cached, asked) = limited(1000, limits);
        // Ann is used again before the third list comes, so Ben goes.
        let first = ask(&cached, &asked, &["ann", "ben", "ann", "cem"]).await;
        assert_eq!(first, ["ann", "ben", "cem"]);
        let second = ask(&cached, &asked, &["ann", "cem", "ben"]).await;
        assert_eq!(second, ["ben"]);
    }
}

#[tokio::test]
async fn a_list_above_the_limit_is_given_and_not_kept() {
    let small = |bytes, entries| SkillsCacheLimits { bytes, entries };
    for limits in [
        small(Some(999), None),
        small(None, Some(1)),
        small(Some(0), None),
        small(None, Some(0)),
    ] {
        let (cached, asked) = limited(1000, limits);
        let persons = ["ann", "ann"];
        assert_eq!(ask(&cached, &asked, &persons).await, persons);
    }
}

/// An empty list takes room too, or many persons without skills would fill the memory.
#[tokio::test]
async fn an_empty_list_is_an_entry() {
    let asked = Arc::default();
    let limits = SkillsCacheLimits {
        entries: Some(1),
        ..SkillsCacheLimits::default()
    };
    let cached = CachingSkillsSource::new(Counting(Arc::clone(&asked)))
        .with_key(|context| Some(person(context)))
        .with_limits(limits);
    for person in ["ann", "ann", "ben", "ann"] {
        cached.skills(&run_of(person)).await.unwrap();
    }
    assert_eq!(asked.load(Ordering::Relaxed), 3);
}

#[test]
fn a_skill_counts_its_texts() {
    let of = |bytes: usize| {
        let text = "x".repeat(bytes);
        let resource = agent_framework_skills::InlineSkillResource::text("r", text.clone());
        let skill = skill("a", "A.", &text)
            .with_resource(resource.unwrap())
            .unwrap();
        skill.held_bytes()
    };
    assert_eq!(of(1000) - of(1), 2 * 999);
}
