//! Finds the moment when a run waits for a person and for nothing else.
//!
//! Copilot can work on several calls at the same time. It says nothing when only questions are left, so the run watches the calls.

use std::collections::HashSet;
use std::time::Duration;

use agent_framework_core::types::Content;
use copilot_sdk::SessionEvent;
use tokio::time::Instant;

use crate::approvals::question_id;
use crate::events::text;

/// Without news for this time, no other question of the same answer comes.
const QUIET: Duration = Duration::from_millis(200);
/// The longest wait for calls that Copilot runs itself. A call that waits for the question looks the same from here.
const LONGEST: Duration = Duration::from_secs(5);

pub(crate) struct Watch {
    pub(crate) questions: Vec<Content>,
    /// The calls that the questions are about.
    asked: HashSet<String>,
    /// The calls that a person allowed and that did not end.
    allowed: HashSet<String>,
    /// All calls that did not end.
    running: HashSet<String>,
    /// Since when only questions can be left.
    since: Instant,
    last_news: Instant,
}

impl Watch {
    /// `left` are questions that waited before this run.
    pub(crate) fn new(left: Vec<Content>) -> Self {
        let now = Instant::now();
        let mut watch = Self {
            questions: Vec::new(),
            asked: HashSet::new(),
            allowed: HashSet::new(),
            running: HashSet::new(),
            since: now,
            last_news: now,
        };
        for question in left {
            watch.ask(question);
        }
        watch
    }

    /// Copilot knows a question by its id. When it uses the id again, only the new question waits.
    pub(crate) fn ask(&mut self, question: Content) {
        let id = question_id(&question);
        self.questions
            .retain(|known| id.is_none() || question_id(known) != id);
        let request = question.as_approval_request();
        let call = request.and_then(|request| request.function_call.as_function_call());
        self.asked.extend(call.map(|call| call.call_id.clone()));
        self.questions.push(question);
        self.restart();
    }

    /// A person allowed this call, so it runs now.
    pub(crate) fn allow(&mut self, call_id: &str) {
        self.allowed.insert(call_id.to_owned());
        self.restart();
    }

    pub(crate) fn tool_ended(&mut self) {
        self.restart();
    }

    pub(crate) fn see(&mut self, event: &SessionEvent) {
        self.last_news = Instant::now();
        let id = text(&event.data, "toolCallId");
        match (event.event_type.as_str(), id) {
            ("tool.execution_start", Some(id)) => {
                self.running.insert(id.to_owned());
            }
            ("tool.execution_complete", Some(id)) => {
                self.running.remove(id);
                if self.allowed.remove(id) {
                    self.restart();
                }
            }
            _ => {}
        }
    }

    fn restart(&mut self) {
        self.last_news = Instant::now();
        self.since = self.last_news;
    }

    /// When the run ends with its questions, if nothing else happens. `None`: it goes on.
    pub(crate) fn end(&self, has_running_tools: bool) -> Option<Instant> {
        if self.questions.is_empty() || has_running_tools || !self.allowed.is_empty() {
            return None;
        }
        let longest = self.since + LONGEST;
        let has_other_calls = self.running.iter().any(|id| !self.asked.contains(id));
        Some(if has_other_calls {
            longest
        } else {
            longest.min(self.last_news + QUIET)
        })
    }
}
