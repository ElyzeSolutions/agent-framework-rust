//! What a caller can replace for one run: the model and the history.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Agent as _, ChatClient, ChatOptions, History, HistoryStore, Values};
use agent_framework_engine::ToolLoop;

use super::ChatAgent;

type Change = dyn Fn(&Arc<dyn ChatClient>) -> Result<Arc<dyn ChatClient>> + Send + Sync;

/// Another model client for one run. It is a value of the run, and an agent below this one does not get it.
///
/// The function gets the client of the agent, so it can put something around it. An error of the function ends the run before a model works.
///
/// The settings of the agent stay. Only the model name that the agent took from its own client does not count: the new client has one.
/// The history follows the new client, so when its service keeps the conversation, the session only gets the id of it.
///
/// ```
/// use std::sync::Arc;
///
/// use agent_framework_agent::{ChatAgent, RunClient};
/// use agent_framework_core::{AgentExt, ChatClient, types::Result};
///
/// # async fn example(agent: ChatAgent, large: Arc<dyn ChatClient>) -> Result<()> {
/// agent.run("A hard question").value(RunClient::of(large)).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct RunClient(Arc<Change>);

impl RunClient {
    /// Takes this client.
    #[must_use]
    pub fn of(client: Arc<dyn ChatClient>) -> Self {
        Self::new(move |_| Ok(Arc::clone(&client)))
    }

    /// Makes the client from the one of the agent, new for each run. A middleware that repeats a run makes it again.
    pub fn new(
        change: impl Fn(&Arc<dyn ChatClient>) -> Result<Arc<dyn ChatClient>> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(change))
    }
}

impl fmt::Debug for RunClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunClient").finish_non_exhaustive()
    }
}

/// Another history for one run. It is a value of the run, and an agent below this one does not get it.
///
/// It takes the place of the histories of the agent that give messages to the model. A history that is only written, for example an audit,
/// stays. The history cannot work next to a conversation that the model service already has: such a run ends with an error.
///
/// ```
/// use agent_framework_agent::{ChatAgent, RunHistory, SessionHistory};
/// use agent_framework_core::{AgentExt, Session, types::Result};
///
/// # async fn example(agent: ChatAgent, session: Session) -> Result<()> {
/// let draft = RunHistory::new(SessionHistory::with_id("draft"));
/// agent.run("Try something").session(&session).value(draft).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct RunHistory(pub History);

impl RunHistory {
    /// A history with this store and the usual rules.
    pub fn new(store: impl HistoryStore + 'static) -> Self {
        Self(History::new(store))
    }
}

impl fmt::Debug for RunHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("RunHistory")
            .field(&self.0.store.id())
            .finish()
    }
}

/// The tool loop of a run: the one of the agent, or the same with the client of the run. `options` are the ones of the run.
pub(super) fn tool_loop(
    agent: &ChatAgent,
    values: &mut Values,
    options: &mut ChatOptions,
    of_run: &ChatOptions,
) -> Result<ToolLoop> {
    let own = &agent.0.tool_loop;
    let Some(RunClient(change)) = values.typed_mut().remove() else {
        return Ok(own.clone());
    };
    let client = change(own.client())?;
    let (known, info) = (own.client().info(), client.info());
    if let Some(key) = new_key(agent, info.session_keys) {
        // An agent below that shares the session would see the handle.
        let text = format!(
            "The client of this run keeps '{key}' in the session, and the agent does not know this key. Name it with `ChatAgentBuilder::session_key`."
        );
        return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
    }
    if of_run.model.is_none() && options.model == known.model {
        options.model.clone_from(&info.model);
    }
    Ok(own.with_client(client))
}

fn new_key(agent: &ChatAgent, keys: &[&'static str]) -> Option<&'static str> {
    let known = agent.session_keys();
    let mut keys = keys.iter().copied();
    keys.find(|key| !known.iter().any(|one| one == key))
}
