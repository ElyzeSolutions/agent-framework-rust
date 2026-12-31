//! A policy check with fixed answers, and one pass through a chain of middleware.

use std::collections::VecDeque;
use std::future::ready;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, Message, Result};
use agent_framework_core::{BoxFuture, Endpoint, Halt, Middleware, MiddlewareFuture, Next, Stage};
use agent_framework_purview::model::Activity;
use agent_framework_purview::{PolicyCheck, PurviewSettings, Verdict};
use agent_framework_testkit::in_time;

/// One question to the check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub text: String,
    pub activity: Activity,
    pub session_id: Option<String>,
    pub user_id: Option<String>,
}

/// A check that gives these answers, one after the other. The last one stays.
#[derive(Clone)]
pub struct Checks {
    answers: Arc<Mutex<VecDeque<Result<bool>>>>,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Checks {
    pub fn new(answers: impl IntoIterator<Item = Result<bool>>) -> Self {
        Self {
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
            asked: Arc::default(),
        }
    }

    /// Lets the prompt through, and says this about the answer.
    pub fn blocks_answer(is_blocked: bool) -> Self {
        Self::new([Ok(false), Ok(is_blocked)])
    }

    /// Lets the prompt through, and fails at the answer.
    pub fn fails_at_answer(error: Error) -> Self {
        Self::new([Ok(false), Err(error)])
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }
}

impl PolicyCheck for Checks {
    fn check<'a>(
        &'a self,
        messages: &'a [&'a Message],
        activity: &'a Activity,
        session_id: Option<&'a str>,
        user_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Verdict>> {
        let texts: Vec<_> = messages.iter().map(|message| message.text()).collect();
        self.asked.lock().unwrap().push(Asked {
            text: texts.join(" "),
            activity: activity.clone(),
            session_id: session_id.map(Into::into),
            user_id: user_id.map(Into::into),
        });
        let mut answers = self.answers.lock().unwrap();
        let answer = if answers.len() > 1 {
            answers.pop_front()
        } else {
            answers.front().cloned()
        };
        let verdict = answer.unwrap().map(|is_blocked| Verdict {
            is_blocked,
            user_id: Some("user-123".to_owned()),
        });
        Box::pin(ready(verdict))
    }
}

type Work<C> = Box<dyn FnOnce(&mut C) + Send>;

/// The run or the model call inside of the middleware.
struct Inside<C>(Mutex<Option<Work<C>>>);

impl<C: Stage> Endpoint<C> for Inside<C> {
    fn call<'a>(&'a self, context: &'a mut C) -> MiddlewareFuture<'a, C> {
        let work = self.0.lock().unwrap().take();
        work.expect("one call")(context);
        Box::pin(ready(Ok(())))
    }
}

/// What a chain of middleware did.
pub struct Passed<C> {
    pub context: C,
    /// The run or the model call started.
    pub is_called: bool,
    pub end: Result<(), Halt>,
}

/// Runs the chain once. The first middleware is the outermost one.
pub async fn pass<C: Stage<Halt = Halt>>(
    chain: Vec<Arc<dyn Middleware<C>>>,
    mut context: C,
    work: impl FnOnce(&mut C) + Send + 'static,
) -> Passed<C> {
    let inside = Inside(Mutex::new(Some(Box::new(work) as Work<C>)));
    let end = in_time(Next::new(&chain, &inside).run(&mut context)).await;
    let is_called = inside.0.lock().unwrap().is_none();
    Passed {
        context,
        is_called,
        end,
    }
}

/// Settings that let a run go on when a check fails.
pub fn tolerant() -> PurviewSettings {
    let mut settings = PurviewSettings::new("Test App");
    settings.ignore_failures = true;
    settings
}
