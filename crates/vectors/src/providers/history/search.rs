//! A tool with which the model searches in the whole conversation.

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::{
    ArgumentError, BoxFuture, ContextProvider, HistoryStore, Session, Tool, ToolContext, ToolError,
    Turn,
};
use agent_framework_types::{Content, JsonMap, Result};
use serde_json::{Value, json};

use super::{VectorHistory, wrong};
use crate::collection::Search;

const NAME: &str = "search_history";
const DESCRIPTION: &str = "Search the full conversation history for information that may not be present in the loaded context.";
const TOP: usize = 5;

/// Gives the model the tool `search_history` for a [`VectorHistory`].
///
/// Use it when the model does not get the whole history, for example with a [compaction](super::VectorHistoryBuilder::compaction). The
/// agent loads and saves the history itself, so this is a provider of its own next to it. The tool sees only the session of the run.
#[derive(Debug, Clone)]
pub struct HistorySearch {
    id: String,
    history: VectorHistory,
    needs_approval: bool,
}

impl HistorySearch {
    /// The search for a history.
    ///
    /// # Errors
    ///
    /// The history has no embedding client.
    pub fn new(history: &VectorHistory) -> Result<Self> {
        if history.0.embedding.is_none() {
            return wrong("A search in a history needs an embedding client in the history.");
        }
        Ok(Self {
            id: format!("{}_search", history.id()),
            history: history.clone(),
            needs_approval: false,
        })
    }

    /// Sets if a person must say yes before each search.
    #[must_use]
    pub fn needs_approval(mut self, needs_approval: bool) -> Self {
        self.needs_approval = needs_approval;
        self
    }

    fn tool(&self, session: &Session) -> Tool {
        let schema = json!({
            "type": "object",
            "properties": {"query": {"type": "string"}},
            "required": ["query"],
            "additionalProperties": false,
        });
        let (history, session) = (self.history.clone(), session.clone());
        let run = move |arguments: JsonMap, _: ToolContext| {
            let (history, session) = (history.clone(), session.clone());
            async move {
                let Some(Value::String(query)) = arguments.get("query") else {
                    let detail = "query must be a string.";
                    return Err(ArgumentError::new("query", "must be a text", detail).into());
                };
                find(&history, &session, query)
                    .await
                    .map_err(ToolError::from)
            }
        };
        let tool = Tool::with_schema(NAME, DESCRIPTION, schema, run);
        let tool = tool.with_property("context_source", self.id.as_str());
        tool.change(|spec| spec.needs_approval = self.needs_approval)
    }
}

async fn find(history: &VectorHistory, session: &Session, query: &str) -> Result<Vec<Content>> {
    let inner = &*history.0;
    inner.ready.ensure(&inner.collection).await?;
    let mut contents = Vec::new();
    for vector in history.embed(vec![query.to_owned()]).await? {
        let search = Search::vector(vector)
            .filter(history.scope(session))
            .top(TOP);
        for found in inner.collection.search(search).await?.collect().await? {
            let message = found.record.to_message()?;
            let mut text = message.text();
            if text.is_empty() {
                text = serde_json::to_string(&message)?;
            }
            contents.push(Content::text(format!("[{}] {text}", message.role)));
        }
    }
    Ok(contents)
}

impl ContextProvider for HistorySearch {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::VECTOR_STORE_HISTORY_PROVIDER);
        Box::pin(async move {
            turn.add_instructions(format!(
                "Use {NAME} when relevant information is not present in the loaded history."
            ));
            let tool = self.tool(&turn.session);
            turn.add_tool(tool);
            Ok(())
        })
    }
}
