//! Several toolboxes for one request.

use agent_framework_core::types::Result;
use agent_framework_core::{Tool, Values};
use futures_util::future::join_all;

use super::{ConsentNeeded, FoundryToolbox};

/// The toolboxes of an agent. One that is down does not stop the others.
#[derive(Debug, Clone, Default)]
pub struct ToolboxSet(Vec<FoundryToolbox>);

/// What the toolboxes have for one request.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ToolboxAnswer {
    /// The tools of all toolboxes. It is empty when a consent is needed.
    pub tools: Vec<Tool>,
    /// The consents that the person must give before the agent runs.
    pub consents: Vec<ConsentNeeded>,
}

impl ToolboxSet {
    /// These toolboxes. Of two with the same name, in small or large letters, the first one stays.
    #[must_use]
    pub fn new(toolboxes: impl IntoIterator<Item = FoundryToolbox>) -> Self {
        let mut kept: Vec<FoundryToolbox> = Vec::new();
        for toolbox in toolboxes {
            let is_known = |one: &FoundryToolbox| one.name().eq_ignore_ascii_case(toolbox.name());
            if !kept.iter().any(is_known) {
                kept.push(toolbox);
            }
        }
        Self(kept)
    }

    /// The toolboxes.
    #[must_use]
    pub fn toolboxes(&self) -> &[FoundryToolbox] {
        &self.0
    }

    /// Connects all toolboxes at once for the request in these values.
    ///
    /// A toolbox that fails is left out, with a line in the log. When one needs a consent, no tool is given: the person decides first.
    pub async fn open(&self, values: &Values) -> ToolboxAnswer {
        let opens = self.0.iter().map(|toolbox| toolbox.tools(values, None));
        let mut answer = ToolboxAnswer::default();
        for (toolbox, result) in self.0.iter().zip(join_all(opens).await) {
            match result {
                Ok(tools) => answer.tools.extend(tools),
                Err(error) => {
                    if let Some(consent) = ConsentNeeded::of(&error) {
                        answer.consents.push(consent.clone());
                        continue;
                    }
                    // The text of the error can have data of the server.
                    tracing::warn!(
                        toolbox = toolbox.name(),
                        kind = ?error.kind(),
                        "a toolbox could not be opened, and the run goes on without its tools"
                    );
                }
            }
        }
        if !answer.consents.is_empty() {
            answer.tools.clear();
        }
        answer
    }

    /// Ends the connections of the request in these values, each after its open calls.
    ///
    /// # Errors
    ///
    /// The first failure of a toolbox. The others still end.
    pub async fn end_request(&self, values: &Values) -> Result<()> {
        let ends = self.0.iter().map(|toolbox| toolbox.end_request(values));
        join_all(ends).await.into_iter().collect()
    }
}
