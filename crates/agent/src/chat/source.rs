//! Opens and closes the tool sources of an agent.

use std::sync::Arc;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::Result;
use agent_framework_core::{ToolSource, Values};

pub(super) type Sources = Vec<Arc<dyn ToolSource>>;

/// Tool sources for one run, behind the ones of the agent. It is a value of the run. The caller closes them.
///
/// ```
/// use std::sync::Arc;
///
/// use agent_framework_agent::{ChatAgent, RunToolSources};
/// use agent_framework_core::{AgentExt, ToolSource, types::Result};
///
/// # async fn example(agent: ChatAgent, server: Arc<dyn ToolSource>) -> Result<()> {
/// agent.run("Hello").value(RunToolSources(vec![server])).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default)]
pub struct RunToolSources(pub Vec<Arc<dyn ToolSource>>);

/// The sources of the agent, and then the ones of the run. A tool of the run does not get them for its own agents.
pub(super) fn for_run(of_agent: &Sources, values: &mut Values) -> Sources {
    let of_run = values.typed_mut().remove::<RunToolSources>();
    let mut sources = of_agent.clone();
    sources.extend(of_run.unwrap_or_default().0);
    sources
}

pub(super) async fn open_all(sources: &Sources) -> Result<()> {
    for (count, source) in sources.iter().enumerate() {
        if let Err(error) = source.open().await {
            for opened in sources.iter().take(count).rev() {
                if let Err(second) = opened.close().await {
                    tracing::warn!(error = %log_text(&second), "a tool source did not close after another one failed");
                }
            }
            return Err(error);
        }
    }
    Ok(())
}

pub(super) async fn close_all(sources: &Sources) -> Result<()> {
    let mut end = Ok(());
    for source in sources.iter().rev() {
        let closed = source.close().await;
        end = end.and(closed);
    }
    end
}
