//! The usual manager: an agent with the prompts of Magentic-One.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Message, Result, Role};
use agent_framework_core::{Agent, BoxFuture, Session, share};
use agent_framework_workflows::{BoxError, Context};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::warn;

use super::MAGENTIC_MANAGER_NAME;
use super::ledger::MagenticProgressLedger;
use super::manager::MagenticManager;
use super::prompts::{MagenticPrompts, fill, in_language, json_in_language, questions};
use super::types::MagenticContext;
use crate::leader::ask_leader;

const PAUSE: Duration = Duration::from_millis(250);

/// What a [`StandardMagenticManager`] remembers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MagenticTaskLedger {
    /// What is known about the task.
    pub facts: String,
    /// The steps.
    pub plan: String,
}

/// Lets an agent plan the work of a Magentic team, look at its progress and write the final answer.
///
/// The agent gets the whole history at each question and a new session, so it needs no memory of its own. Its options, instructions and
/// context providers count.
pub struct StandardMagenticManager {
    agent: Arc<dyn Agent>,
    prompts: MagenticPrompts,
    language: Option<String>,
    attempts: usize,
    ledger: Mutex<Option<MagenticTaskLedger>>,
}

impl StandardMagenticManager {
    /// Starts with the agent.
    #[must_use]
    pub fn new(agent: impl Agent + 'static) -> Self {
        Self {
            agent: share(agent, |it| it),
            prompts: MagenticPrompts::default(),
            language: None,
            attempts: 3,
            ledger: Mutex::default(),
        }
    }

    /// Other prompts.
    #[must_use]
    pub fn prompts(mut self, prompts: MagenticPrompts) -> Self {
        self.prompts = prompts;
        self
    }

    /// The language in which the agent writes, for example `French`. Without one, the agent decides. An empty text is none.
    #[must_use]
    pub fn response_language(mut self, language: &str) -> Self {
        let language = language.trim();
        self.language = (!language.is_empty()).then(|| language.to_owned());
        self
    }

    /// How often the agent can answer the question about the progress, when its answer is not the wanted JSON or names nobody of the
    /// team. The default is 3, and the smallest number is 1.
    #[must_use]
    pub fn progress_attempts(mut self, attempts: usize) -> Self {
        self.attempts = attempts.max(1);
        self
    }

    /// Begins with these facts and this plan.
    #[must_use]
    pub fn with_task_ledger(self, ledger: MagenticTaskLedger) -> Self {
        *self.lock() = Some(ledger);
        self
    }

    /// The last facts and the last plan.
    #[must_use]
    pub fn task_ledger(&self) -> Option<MagenticTaskLedger> {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Option<MagenticTaskLedger>> {
        self.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the agent with the whole history, and gives its last message.
    async fn ask(
        &self,
        history: &[Message],
        questions: &[Message],
        ctx: &Context,
    ) -> Result<Message> {
        let input = history.iter().chain(questions).cloned().collect();
        let answer = ask_leader(&self.agent, input, Session::new(), None, ctx);
        let mut messages = answer.await?.messages;
        messages.pop().ok_or_else(|| {
            let text = "Agent returned no messages in response.";
            Error::new(ErrorKind::Agent, text)
        })
    }

    /// Asks for the facts and for the plan, and joins both.
    async fn write_plan(
        &self,
        task: &MagenticContext,
        facts_prompt: String,
        plan_prompt: &str,
        ctx: &Context,
    ) -> Result<Message> {
        let team = team_text(task);
        let language = self.language.as_deref();
        let mut questions = vec![Message::user(in_language(&facts_prompt, language))];
        let facts = self.ask(&task.chat_history, &questions, ctx).await?;
        let facts_text = facts.text();
        questions.push(only_text(&facts));
        let prompt = fill(plan_prompt, &[("team", &team)]);
        questions.push(Message::user(in_language(&prompt, language)));
        let plan = self.ask(&task.chat_history, &questions, ctx).await?.text();
        let values = [
            ("task", task.task.as_str()),
            ("team", &team),
            ("facts", &facts_text),
            ("plan", &plan),
        ];
        let full = fill(&self.prompts.task_ledger_full, &values);
        *self.lock() = Some(MagenticTaskLedger {
            facts: facts_text,
            plan,
        });
        Ok(Message::assistant(full).with_author(MAGENTIC_MANAGER_NAME))
    }

    async fn first_plan(&self, task: &MagenticContext, ctx: &Context) -> Result<Message> {
        let facts = fill(&self.prompts.task_ledger_facts, &[("task", &task.task)]);
        let plan = &self.prompts.task_ledger_plan;
        self.write_plan(task, facts, plan, ctx).await
    }

    async fn better_plan(&self, task: &MagenticContext, ctx: &Context) -> Result<Message> {
        let old = self.task_ledger().ok_or_else(|| {
            let text =
                "replan() called before plan(); call plan() once before requesting a replan.";
            Error::new(ErrorKind::Workflow, text)
        })?;
        let values = [("task", task.task.as_str()), ("old_facts", &old.facts)];
        let facts = fill(&self.prompts.task_ledger_facts_update, &values);
        let plan = &self.prompts.task_ledger_plan_update;
        self.write_plan(task, facts, plan, ctx).await
    }

    async fn progress(
        &self,
        task: &MagenticContext,
        ctx: &Context,
    ) -> Result<MagenticProgressLedger> {
        if task.participants.is_empty() {
            let text = "No participants configured; cannot determine next speaker.";
            return Err(Error::new(ErrorKind::Workflow, text));
        }
        let names: Vec<&str> = task.participants.iter().map(|one| &*one.name).collect();
        let list = names.join(", ");
        let (questions, schema) = questions(&list);
        let values = [
            ("task", task.task.as_str()),
            ("team", &team_text(task)),
            ("names", &list),
            ("questions", &questions),
            ("schema", &schema),
        ];
        let prompt = fill(&self.prompts.progress_ledger, &values);
        let prompt = json_in_language(&prompt, self.language.as_deref());
        let question = [Message::user(prompt)];
        let mut attempt = 0;
        loop {
            attempt += 1;
            let answer = self.ask(&task.chat_history, &question, ctx).await?.text();
            let ledger = MagenticProgressLedger::read(&answer);
            let is_last = attempt >= self.attempts;
            let problem = match ledger {
                Ok(ledger) => {
                    let name = ledger.next_speaker.answer.as_str();
                    // The last answer with an unknown name ends the task. A new plan would not help.
                    if ledger.is_request_satisfied.answer || names.contains(&name) || is_last {
                        return Ok(ledger);
                    }
                    format!("Unknown next speaker '{name}'. Valid names: {list}.")
                }
                Err(problem) if is_last => {
                    let text = format!(
                        "Progress ledger parse failed after {attempt} attempt(s): {problem}"
                    );
                    return Err(Error::new(ErrorKind::InvalidValue, text).with_source(problem));
                }
                Err(problem) => problem.to_string(),
            };
            warn!(attempt, "the answer about the progress has a mistake");
            let all = self.attempts;
            ctx.warn(format!(
                "Progress ledger attempt failed ({attempt}/{all}): {problem}"
            ));
            let steps = u32::try_from(attempt).unwrap_or(u32::MAX);
            tokio::time::sleep(PAUSE.saturating_mul(steps)).await;
        }
    }

    async fn last_answer(&self, task: &MagenticContext, ctx: &Context) -> Result<Message> {
        let prompt = fill(&self.prompts.final_answer, &[("task", &task.task)]);
        let question = [Message::user(in_language(
            &prompt,
            self.language.as_deref(),
        ))];
        let answer = self.ask(&task.chat_history, &question, ctx).await?;
        let author = answer.author_name.clone();
        let author = author.unwrap_or_else(|| MAGENTIC_MANAGER_NAME.to_owned());
        Ok(Message::assistant(answer.text()).with_author(author))
    }
}

impl MagenticManager for StandardMagenticManager {
    fn plan<'a>(
        &'a self,
        task: MagenticContext,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<Message, BoxError>> {
        Box::pin(async move { Ok(self.first_plan(&task, ctx).await?) })
    }

    fn replan<'a>(
        &'a self,
        task: MagenticContext,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<Message, BoxError>> {
        Box::pin(async move { Ok(self.better_plan(&task, ctx).await?) })
    }

    fn create_progress_ledger<'a>(
        &'a self,
        task: MagenticContext,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<MagenticProgressLedger, BoxError>> {
        Box::pin(async move { Ok(self.progress(&task, ctx).await?) })
    }

    fn prepare_final_answer<'a>(
        &'a self,
        task: MagenticContext,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<Message, BoxError>> {
        Box::pin(async move { Ok(self.last_answer(&task, ctx).await?) })
    }

    fn agents(&self) -> Vec<Arc<dyn Agent>> {
        vec![Arc::clone(&self.agent)]
    }

    fn save(&self) -> Result<Value> {
        Ok(serde_json::to_value(&*self.lock())?)
    }

    fn restore(&self, state: Value) -> Result<()> {
        *self.lock() = serde_json::from_value(state)?;
        Ok(())
    }
}

/// The names and descriptions of the participants, one in each line.
fn team_text(task: &MagenticContext) -> String {
    let members = task.participants.iter();
    let lines: Vec<_> = members
        .map(|one| format!("- {}: {}", one.name, one.description))
        .collect();
    lines.join("\n")
}

/// The thoughts and calls of the agent do not go back to it: they belong to a session that has ended.
fn only_text(message: &Message) -> Message {
    Message {
        author_name: message.author_name.clone(),
        ..Message::new(Role::ASSISTANT, vec![message.text().into()])
    }
}

impl std::fmt::Debug for StandardMagenticManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StandardMagenticManager")
            .field("agent", self.agent.info())
            .field("attempts", &self.attempts)
            .finish_non_exhaustive()
    }
}
