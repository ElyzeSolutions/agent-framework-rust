//! Opens and closes the tool sources of an agent.

use std::sync::Arc;

use agent_framework_core::ToolSource;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::Result;

pub(super) type Sources = Vec<Arc<dyn ToolSource>>;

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
