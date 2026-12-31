//! `test_magentic.py`

mod builder;
mod context;
mod extract_json;
mod participants;
mod plan_review;
mod storage;
mod test_magentic_workflow;
mod test_standard_manager;

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Message;
use agent_framework_orchestrations::{
    GroupChatRequestMessage, MAGENTIC_MANAGER_NAME, MagenticBuilder, MagenticContext,
    MagenticManager, MagenticProgressLedger,
};
use agent_framework_workflows::{BoxError, Context, Executor};

type Look = Arc<dyn Fn(usize, &MagenticContext) -> MagenticProgressLedger + Send + Sync>;

/// What a manager was asked.
#[derive(Default)]
pub struct Seen {
    /// The questions about the progress.
    pub looks: Vec<MagenticContext>,
    pub replans: usize,
}

/// A manager without a model.
#[derive(Clone)]
pub struct FakeManager {
    look: Look,
    pub seen: Arc<Mutex<Seen>>,
}

impl FakeManager {
    /// The function gets the number of the look, which begins with 1.
    pub fn new(
        look: impl Fn(usize, &MagenticContext) -> MagenticProgressLedger + Send + Sync + 'static,
    ) -> Self {
        Self {
            look: Arc::new(look),
            seen: Arc::default(),
        }
    }

    /// Is satisfied at once.
    pub fn satisfied() -> Self {
        Self::new(|_, _| MagenticProgressLedger::satisfied())
    }

    /// Asks "agentA" one time.
    pub fn once() -> Self {
        Self::new(|look, _| match look {
            1 => MagenticProgressLedger::speak("agentA", "say hi"),
            _ => MagenticProgressLedger::satisfied(),
        })
    }

    pub fn looks(&self) -> usize {
        self.seen.lock().unwrap().looks.len()
    }
}

type Answer<'a, T> = BoxFuture<'a, Result<T, BoxError>>;

fn plan(task: &MagenticContext, facts: &str, steps: &str) -> Message {
    let task = &task.task;
    let text = format!("Task: {task}\n\nFacts:\n{facts}\n\nPlan:\n{steps}");
    Message::assistant(text).with_author(MAGENTIC_MANAGER_NAME)
}

impl MagenticManager for FakeManager {
    fn plan<'a>(&'a self, task: MagenticContext, _: &'a Context) -> Answer<'a, Message> {
        let plan = plan(&task, "GIVEN OR VERIFIED FACTS\n- A", "- Do X\n- Do Y");
        Box::pin(std::future::ready(Ok(plan)))
    }

    fn replan<'a>(&'a self, task: MagenticContext, _: &'a Context) -> Answer<'a, Message> {
        self.seen.lock().unwrap().replans += 1;
        let plan = plan(&task, "GIVEN OR VERIFIED FACTS\n- A2", "- Do Z");
        Box::pin(std::future::ready(Ok(plan)))
    }

    fn create_progress_ledger<'a>(
        &'a self,
        task: MagenticContext,
        _: &'a Context,
    ) -> Answer<'a, MagenticProgressLedger> {
        let mut seen = self.seen.lock().unwrap();
        let ledger = (self.look)(seen.looks.len() + 1, &task);
        seen.looks.push(task);
        Box::pin(std::future::ready(Ok(ledger)))
    }

    fn prepare_final_answer<'a>(
        &'a self,
        _: MagenticContext,
        _: &'a Context,
    ) -> Answer<'a, Message> {
        let answer = Message::assistant("FINAL").with_author(MAGENTIC_MANAGER_NAME);
        Box::pin(std::future::ready(Ok(answer)))
    }
}

/// A participant that never answers.
fn dummy(name: &str) -> Executor {
    let build = Executor::builder(name);
    let build = build.on(|_: GroupChatRequestMessage, _: Context| std::future::ready(Ok(())));
    build.build().unwrap()
}

/// The participant "agentA" and this manager.
fn team(manager: &FakeManager) -> MagenticBuilder {
    let manager = manager.clone();
    MagenticBuilder::new([dummy("agentA")]).manager(move || manager.clone())
}
