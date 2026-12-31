//! The six tools of the model.

use std::collections::BTreeSet;
use std::future::ready;
use std::sync::Arc;

use agent_framework_agent::child_values;
use agent_framework_core::{Agent, RunRequest, Session, Tool, ToolContext, ToolError};
use futures_util::future::select_all;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::execution::Execution;
use super::provider::Settings;
use super::runtime::{Runtime, Tasks, Tracked, entries};
use super::state::{BackgroundTaskInfo, BackgroundTaskStatus as Status, TaskState};
use super::texts;
use crate::tools::{NoInput, list_of, object, tool};

/// What a tool says. A mistake of the model is a text too, so it does not count as a failure of the run.
type Said = Result<String, ToolError>;

/// The tasks of the session of one run.
#[derive(Clone)]
pub(super) struct Calls {
    pub(super) settings: Arc<Settings>,
    pub(super) runtime: Arc<Runtime>,
    pub(super) session: Session,
}

/// The input of `background_agents_start_task`.
#[derive(Deserialize)]
struct Start {
    agent_name: String,
    input: String,
    description: String,
}

/// The input of `background_agents_wait_for_first_completion`.
#[derive(Deserialize)]
struct Wait {
    task_ids: Vec<i64>,
}

/// The input of `background_agents_continue_task`.
#[derive(Deserialize)]
struct Continue {
    task_id: i64,
    text: String,
}

/// The input of the tools for one task.
#[derive(Deserialize)]
struct OfTask {
    task_id: i64,
}

fn new_execution_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn not_found(id: i64) -> String {
    format!("Error: No task found with ID {id}.")
}

/// A headline and one line for each task.
pub(super) fn list(headline: &str, tasks: &[BackgroundTaskInfo]) -> String {
    let lines = tasks.iter().map(BackgroundTaskInfo::line);
    let lines: Vec<_> = std::iter::once(headline.to_owned()).chain(lines).collect();
    lines.join("\n")
}

impl Calls {
    /// All tasks, with their state of now.
    pub(super) fn tasks(&self) -> agent_framework_core::types::Result<Vec<BackgroundTaskInfo>> {
        let tasks = self.runtime.lock();
        tasks.refresh(&self.session, &self.settings.id)
    }

    /// Starts a run of an agent. The run knows nothing of the run that calls it.
    fn execute(
        &self,
        agent: &Arc<dyn Agent>,
        id: String,
        input: &str,
        session: &Session,
        context: &ToolContext,
    ) -> Arc<Execution> {
        let mut request = RunRequest::new(input);
        request.session = Some(session.clone());
        request.limits.clone_from(&self.settings.limits);
        if self.settings.shares_values {
            request.values = child_values(&context.values);
        }
        Execution::start(agent, id, request)
    }

    /// The error when there is no place for one more running task.
    fn no_place(&self, tasks: &Tasks) -> Option<String> {
        let most = self.settings.most_running?;
        let is_full = tasks.running().count() >= most.get();
        is_full.then(|| {
            format!("Error: {most} background tasks are running, and this is the limit. Wait until one of them completes.")
        })
    }

    fn start(&self, input: &Start, context: &ToolContext) -> Said {
        let mut tasks = self.runtime.lock();
        if tasks.is_closed {
            let text = "Error: Session is being released; cannot start a new background task.";
            return Ok(text.to_owned());
        }
        let Some(agent) = self.settings.agent(&input.agent_name) else {
            let known: Vec<_> = self.settings.names().collect();
            return Ok(format!(
                "Error: No background agent found with name '{}'. Available agents: {}",
                input.agent_name,
                known.join(", ")
            ));
        };
        if let Some(text) = self.no_place(&tasks) {
            return Ok(text);
        }
        let execution_id = new_execution_id();
        // The entry comes first: when the session is damaged, nothing starts.
        let mut info = BackgroundTaskInfo::new(0, &input.agent_name, &input.description);
        info.begin(&execution_id);
        let key = &self.settings.id;
        // An older copy of a session has an older counter.
        let next_id = tasks.next_id;
        tasks.next_id = self.session.update(key, |state: &mut TaskState| {
            info.id = state.next_task_id.max(next_id);
            state.next_task_id = info.id.saturating_add(1);
            state.tasks.push(info.clone());
            state.next_task_id
        })?;
        let session = Session::new();
        let execution = self.execute(agent, execution_id, &input.input, &session, context);
        tasks
            .tracked
            .insert(info.id, Tracked { execution, session });
        Ok(format!(
            "Background task {} started on agent '{}'.",
            info.id, info.agent_name
        ))
    }

    async fn wait(self, input: Wait) -> Said {
        let key = &self.settings.id;
        let mut asked = input.task_ids;
        let mut seen = BTreeSet::new();
        asked.retain(|id| seen.insert(*id));
        let waiting: Vec<_> = {
            let tasks = self.runtime.lock();
            if tasks.is_closed {
                let text = "Error: Session is being released; cannot wait for background tasks.";
                return Ok(text.to_owned());
            }
            if asked.is_empty() {
                return Ok("Error: No task IDs provided.".to_owned());
            }
            let entries = entries(&self.session, key)?;
            let running = |id: &i64| {
                let info = entries.iter().find(|it| it.id == *id)?;
                let is_running = info.status == Status::Running;
                let execution = tasks.execution(info).filter(|_| is_running)?;
                Some((*id, Arc::clone(execution)))
            };
            asked.iter().filter_map(running).collect()
        };
        if waiting.is_empty() {
            let tasks = self.tasks()?;
            let ended =
                |it: &&BackgroundTaskInfo| it.status != Status::Running && seen.contains(&it.id);
            return Ok(match tasks.iter().find(ended) {
                Some(it) => format!(
                    "Task {} is not running; current status: {}.",
                    it.id, it.status
                ),
                None => {
                    "Error: None of the specified task IDs correspond to running tasks.".to_owned()
                }
            });
        }
        let limit = self.settings.longest_wait;
        let first = select_all(waiting.iter().map(|(_, it)| Box::pin(it.ended())));
        // No lock stays over the wait. When the run stops here, the tasks go on.
        let _ = tokio::time::timeout(limit, first).await;
        let ended = waiting
            .iter()
            .find_map(|(id, it)| it.outcome().map(|outcome| (*id, it, outcome)));
        let Some((id, execution, outcome)) = ended else {
            return Ok(format!(
                "No background task completed within {} seconds. The tasks are still running; call this tool again if you wish to continue waiting.",
                limit.as_secs_f64()
            ));
        };
        // Another call can have continued or cleared the task in between. The answer is about the run that this call waited for, and a
        // newer run stays as it is.
        let _tasks = self.runtime.lock();
        let is_known = self.session.update(key, |state: &mut TaskState| {
            let Some(info) = state.find_mut(id) else {
                return false;
            };
            let is_same = info.execution_id.as_deref() == Some(execution.id());
            if is_same && info.status == Status::Running {
                info.end(&outcome);
            }
            true
        })?;
        let status = if is_known {
            outcome.status().as_str()
        } else {
            "Unknown"
        };
        Ok(format!("Task {id} finished with status: {status}."))
    }

    fn results(&self, input: &OfTask, _: &ToolContext) -> Said {
        let id = input.task_id;
        let tasks = self.tasks()?;
        let Some(info) = tasks.into_iter().find(|it| it.id == id) else {
            return Ok(not_found(id));
        };
        let text = |text: Option<String>, other: &str| {
            let text = text.filter(|text| !text.is_empty());
            text.unwrap_or_else(|| other.to_owned())
        };
        Ok(match info.status {
            Status::Completed => text(info.result_text, "(no output)"),
            Status::Failed => format!("Task failed: {}", text(info.error_text, "Unknown error")),
            Status::Lost => "Task state was lost (reference unavailable).".to_owned(),
            Status::Running => format!("Task {id} is still running."),
        })
    }

    fn all(&self, _: &NoInput, _: &ToolContext) -> Said {
        let tasks = self.tasks()?;
        if tasks.is_empty() {
            return Ok("No tasks.".to_owned());
        }
        Ok(list("Tasks:", &tasks))
    }

    fn go_on(&self, input: &Continue, context: &ToolContext) -> Said {
        let id = input.task_id;
        let mut tasks = self.runtime.lock();
        if tasks.is_closed {
            let text = "Error: Session is being released; cannot continue a background task.";
            return Ok(text.to_owned());
        }
        let key = &self.settings.id;
        let entries = tasks.refresh(&self.session, key)?;
        let Some(info) = entries.iter().find(|it| it.id == id) else {
            return Ok(not_found(id));
        };
        let error = match info.status {
            Status::Lost => {
                Some("cannot be continued because its session was lost. Start a new task instead.")
            }
            Status::Running => Some("is still running. Wait for it to complete before continuing."),
            Status::Completed | Status::Failed => None,
        };
        if let Some(error) = error {
            return Ok(format!("Error: Task {id} {error}"));
        }
        let Some(agent) = self.settings.agent(&info.agent_name) else {
            let name = &info.agent_name;
            return Ok(format!("Error: Agent '{name}' is no longer available."));
        };
        let Some(tracked) = tasks.tracked.get(&id) else {
            return Ok(format!(
                "Error: Session for task {id} is no longer available."
            ));
        };
        // Else two runs would work with one conversation, or the answer of the other run would go away unread.
        if tasks.execution(info).is_none() {
            return Ok(format!(
                "Error: Task {id} was continued from another copy of this session and cannot be continued here. Start a new task instead."
            ));
        }
        let session = tracked.session.clone();
        if let Some(text) = self.no_place(&tasks) {
            return Ok(text);
        }
        let execution_id = new_execution_id();
        self.session.update(key, |state: &mut TaskState| {
            if let Some(info) = state.find_mut(id) {
                info.begin(&execution_id);
            }
        })?;
        let execution = self.execute(agent, execution_id, &input.text, &session, context);
        tasks.tracked.insert(id, Tracked { execution, session });
        Ok(format!("Task {id} continued with new input."))
    }

    fn clear(&self, input: &OfTask, _: &ToolContext) -> Said {
        let id = input.task_id;
        let mut tasks = self.runtime.lock();
        if tasks.is_closed {
            let text = "Error: Session is being released; cannot clear tasks.";
            return Ok(text.to_owned());
        }
        let key = &self.settings.id;
        let entries = tasks.refresh(&self.session, key)?;
        let Some(info) = entries.iter().find(|it| it.id == id) else {
            return Ok(not_found(id));
        };
        if info.status == Status::Running {
            return Ok(format!(
                "Error: Task {id} is still running. Wait for it to complete before clearing."
            ));
        }
        self.session.update(key, |state: &mut TaskState| {
            state.tasks.retain(|it| it.id != id);
        })?;
        // The run can belong to another copy of the session, and that one still needs it.
        if tasks.execution(info).is_some() {
            tasks.tracked.remove(&id);
        }
        Ok(format!("Task {id} cleared."))
    }

    pub(super) fn tools(&self) -> [Tool; 6] {
        let text = json!({"type": "string"});
        let id = json!({"type": "integer"});
        let one = object(&json!({"task_id": id}), &["task_id"]);
        let start = object(
            &json!({"agent_name": text, "input": text, "description": text}),
            &["agent_name", "input", "description"],
        );
        let more = object(&json!({"task_id": id, "text": text}), &["task_id", "text"]);
        [
            self.at_once("start_task", texts::START, start, Self::start),
            tool(
                self,
                "background_agents_wait_for_first_completion",
                texts::WAIT,
                object(&json!({"task_ids": list_of(&id)}), &["task_ids"]),
                Self::wait,
            ),
            self.at_once(
                "get_task_results",
                texts::RESULTS,
                one.clone(),
                Self::results,
            ),
            self.at_once(
                "get_all_tasks",
                texts::ALL,
                object(&json!({}), &[]),
                Self::all,
            ),
            self.at_once("continue_task", texts::CONTINUE, more, Self::go_on),
            self.at_once("clear_completed_task", texts::CLEAR, one, Self::clear),
        ]
    }

    /// A tool that waits for nothing.
    fn at_once<A: DeserializeOwned + Send + 'static>(
        &self,
        name: &str,
        description: &str,
        schema: Value,
        run: fn(&Self, &A, &ToolContext) -> Said,
    ) -> Tool {
        let calls = self.clone();
        let name = format!("background_agents_{name}");
        Tool::with_schema(name, description, schema, move |input: A, context| {
            ready(run(&calls, &input, &context))
        })
    }
}
