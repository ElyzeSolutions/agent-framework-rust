//! Gives the model the agents and the tools for them.

use std::collections::BTreeSet;
use std::fmt;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{Agent, BoxFuture, ContextProvider, RunLimits, Session, StateId, Turn};

use super::release::Release;
use super::state::{BackgroundTaskInfo, BackgroundTaskStatus};
use super::texts::INSTRUCTIONS;
use super::tools::{Calls, list};
use super::{BackgroundTasks, runtime::Runtime};
use crate::texts::fill;

/// Lets the model give tasks to other agents, which work at the same time.
///
/// It adds six tools (`background_agents_start_task` and so on), instructions with the names and descriptions of the agents, and one
/// message with the tasks as they are at the start of the run.
///
/// **Trust.** The model writes the input of a task, so a text from outside can steer it, and it reads what the agent answers. Give it only
/// agents that may see what this agent sees.
///
/// ```
/// use std::sync::Arc;
///
/// use agent_framework_agent::ChatAgent;
/// use agent_framework_core::{ChatClient, types::Result};
/// use agent_framework_harness::BackgroundAgentsProvider;
///
/// # fn example(client: impl ChatClient + Clone + 'static) -> Result<ChatAgent> {
/// let expert = ChatAgent::builder(client.clone()).name("researcher").description("Finds facts.").build()?;
/// let background = BackgroundAgentsProvider::new([Arc::new(expert) as _])?;
/// ChatAgent::builder(client).provider(background).build()
/// # }
/// ```
#[derive(Clone)]
pub struct BackgroundAgentsProvider {
    settings: Arc<Settings>,
    tasks: BackgroundTasks,
}

#[derive(Clone)]
pub(super) struct Settings {
    pub(super) id: Arc<str>,
    agents: Vec<Known>,
    instructions: String,
    agent_list: String,
    pub(super) longest_wait: Duration,
    pub(super) most_running: Option<NonZeroUsize>,
    pub(super) limits: Option<RunLimits>,
    pub(super) shares_values: bool,
}

#[derive(Clone)]
struct Known {
    name: Arc<str>,
    /// The name in small letters.
    key: String,
    agent: Arc<dyn Agent>,
}

impl Settings {
    /// The agent with this name. Capital and small letters are the same.
    pub(super) fn agent(&self, name: &str) -> Option<&Arc<dyn Agent>> {
        let key = name.to_lowercase();
        let known = self.agents.iter().find(|known| known.key == key)?;
        Some(&known.agent)
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.agents.iter().map(|known| &*known.name)
    }
}

impl fmt::Debug for BackgroundAgentsProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackgroundAgentsProvider")
            .field("id", &self.settings.id)
            .field("agents", &self.settings.names().collect::<Vec<_>>())
            .field("tasks", &self.tasks)
            .finish_non_exhaustive()
    }
}

impl BackgroundAgentsProvider {
    /// The usual id of the provider.
    pub const ID: &'static str = "background_agents";

    /// The usual longest wait for a task, see [`with_longest_wait`](Self::with_longest_wait).
    pub const LONGEST_WAIT: Duration = Duration::from_secs(300);

    /// A provider for these agents.
    ///
    /// # Errors
    ///
    /// There is no agent, one has no name, or two have the same name. Capital and small letters are the same.
    pub fn new(agents: impl IntoIterator<Item = Arc<dyn Agent>>) -> Result<Self> {
        let refuse = |text: String| Err(Error::new(ErrorKind::InvalidValue, text));
        let mut known = Vec::new();
        let mut keys = BTreeSet::new();
        for agent in agents {
            let name = agent.info().name.clone();
            let Some(name) = name.filter(|name| !name.trim().is_empty()) else {
                return refuse("All background agents must have a non-empty name.".to_owned());
            };
            let key = name.to_lowercase();
            if !keys.insert(key.clone()) {
                return refuse(format!(
                    "Duplicate background agent name: '{name}'. Agent names must be unique (case-insensitive)."
                ));
            }
            known.push(Known { name, key, agent });
        }
        if known.is_empty() {
            return refuse("At least one background agent must be provided.".to_owned());
        }
        let settings = Settings {
            id: Self::ID.into(),
            agent_list: list_of(&known),
            agents: known,
            instructions: INSTRUCTIONS.to_owned(),
            longest_wait: Self::LONGEST_WAIT,
            most_running: None,
            limits: None,
            shares_values: false,
        };
        Ok(Self {
            settings: Arc::new(settings),
            tasks: BackgroundTasks::new(),
        })
    }

    fn change(mut self, change: impl FnOnce(&mut Settings)) -> Self {
        change(Arc::make_mut(&mut self.settings));
        self
    }

    /// Sets the id. The tasks are kept under it, so two providers with two ids have different tasks.
    #[must_use]
    pub fn with_id(self, id: impl Into<Arc<str>>) -> Self {
        self.change(|settings| settings.id = id.into())
    }

    /// Sets the instructions. `{background_agents}` becomes the list of the agents.
    #[must_use]
    pub fn with_instructions(self, instructions: impl Into<String>) -> Self {
        self.change(|settings| settings.instructions = instructions.into())
    }

    /// Sets the text for the list of the agents.
    #[must_use]
    pub fn with_agent_list(self, text: impl Into<String>) -> Self {
        self.change(|settings| settings.agent_list = text.into())
    }

    /// Sets how long one call of the model waits for a task. After this time the task still works, and the model can wait again.
    ///
    /// # Errors
    ///
    /// The time is zero.
    pub fn with_longest_wait(self, wait: Duration) -> Result<Self> {
        if wait.is_zero() {
            let text = "The longest wait for a background task must not be zero.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(self.change(|settings| settings.longest_wait = wait))
    }

    /// Sets how many tasks of a session can run at the same time. Without it there is no limit but the one of the tool calls.
    #[must_use]
    pub fn with_most_running(self, most: NonZeroUsize) -> Self {
        self.change(|settings| settings.most_running = Some(most))
    }

    /// Sets the limits of each task. Without them, a task has the ones of its agent. The limits of the outer run never count for a task,
    /// because it can live longer.
    #[must_use]
    pub fn with_limits(self, limits: RunLimits) -> Self {
        self.change(|settings| settings.limits = Some(limits))
    }

    /// Gives the values of the outer run to the tasks, for example the person who asks. A task can still have them after the end of that
    /// run, so a value that ends with the request does not belong there.
    #[must_use]
    pub fn shares_values(self) -> Self {
        self.change(|settings| settings.shares_values = true)
    }

    /// Keeps the tasks here, see [`BackgroundTasks`].
    #[must_use]
    pub fn with_tasks(mut self, tasks: &BackgroundTasks) -> Self {
        self.tasks = tasks.clone();
        self
    }

    fn calls(&self, session: &Session, runtime: Arc<Runtime>) -> Calls {
        Calls {
            settings: Arc::clone(&self.settings),
            runtime,
            session: session.clone(),
        }
    }

    /// The tasks of a session, with their state of now.
    ///
    /// # Errors
    ///
    /// The list in the session is damaged.
    pub fn tasks(&self, session: &Session) -> Result<Vec<BackgroundTaskInfo>> {
        let runtime = self.tasks.open(&self.settings.id, session);
        self.calls(session, runtime).tasks()
    }

    /// The tasks of a session that still run.
    ///
    /// # Errors
    ///
    /// The list in the session is damaged.
    pub fn running_tasks(&self, session: &Session) -> Result<Vec<BackgroundTaskInfo>> {
        let mut tasks = self.tasks(session)?;
        tasks.retain(|task| task.status == BackgroundTaskStatus::Running);
        Ok(tasks)
    }

    /// Stops the tasks of a session and forgets them. Call it when the program puts the session away.
    ///
    /// The tasks get this much time to stop in order. Then they end at their next wait. The session says how each one ended, and a result
    /// that was there stays in it. A later run of the session can start new tasks.
    ///
    /// # Errors
    ///
    /// The list in the session is damaged. The tasks are gone also then.
    pub async fn release_session(&self, session: &Session, time: Duration) -> Result<()> {
        self.release(session).stop(time).await
    }

    /// The same for a session whose tasks all ended.
    ///
    /// # Errors
    ///
    /// A task still runs. Then nothing changes. Or the list in the session is damaged.
    pub fn release_idle_session(&self, session: &Session) -> Result<()> {
        self.release(session).when_idle()
    }

    fn release<'a>(&'a self, session: &'a Session) -> Release<'a> {
        Release {
            tasks: &self.tasks,
            provider: &self.settings.id,
            session,
        }
    }
}

impl ContextProvider for BackgroundAgentsProvider {
    fn id(&self) -> &str {
        &self.settings.id
    }

    fn state_ids(&self) -> Vec<StateId> {
        let agents = self.settings.agents.iter();
        agents.flat_map(|known| known.agent.state_ids()).collect()
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::BACKGROUND_AGENTS_PROVIDER);
        Box::pin(async move {
            let settings = &self.settings;
            let runtime = self.tasks.open(&settings.id, &turn.session);
            let calls = self.calls(&turn.session, runtime);
            let tasks = calls.tasks()?;
            let values = [("background_agents", &settings.agent_list)];
            turn.add_instructions(fill(&settings.instructions, &values));
            for tool in calls.tools() {
                turn.add_tool(tool);
            }
            if !tasks.is_empty() {
                let message = Message::user(list("### Current background tasks", &tasks));
                turn.add_messages(&settings.id, [message]);
            }
            Ok(())
        })
    }
}

/// The usual list of the agents.
fn list_of(agents: &[Known]) -> String {
    let mut lines = vec!["Available background agents:".to_owned()];
    for known in agents {
        let description = known.agent.info().description.as_deref();
        lines.push(match description.filter(|text| !text.is_empty()) {
            Some(text) => format!("- {}: {text}", known.name),
            None => format!("- {}", known.name),
        });
    }
    lines.join("\n")
}
