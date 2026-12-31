//! Decides which runs of a server have surfaces.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Agent, Tool};
use serde_json::Value;

pub(crate) use super::generate::has_surfaces;
use super::{A2ui, A2uiAgent, context};
use crate::json::is_filled;

/// The agent of a run with surfaces.
pub(crate) struct Plan {
    pub(crate) agent: A2uiAgent,
    /// The tool of the client that the agent does not get, because the one of the server does its work.
    pub(crate) client_tool: String,
}

impl Plan {
    /// Puts surfaces around the agent of one run. `None`: the run has none, or its agent makes them already.
    ///
    /// The server decides with its settings. The client can only say no, and name its own tool. A tool that the program or the client
    /// brings under the same name wins.
    pub(crate) fn of(
        agent: &Arc<dyn Agent>,
        settings: Option<&A2ui>,
        forwarded: Option<&JsonMap>,
        tools: impl IntoIterator<Item = impl AsRef<[Tool]>>,
    ) -> Option<Self> {
        let settings = settings?;
        let wish = context::wish(forwarded);
        if wish.is_some_and(|wish| !is_filled(wish)) {
            return None;
        }
        let name = &settings.tool_name;
        let has_tool =
            |tools: &[Tool]| has_surfaces(tools) || tools.iter().any(|tool| tool.name() == name);
        if tools.into_iter().any(|tools| has_tool(tools.as_ref())) {
            return None;
        }
        let client_tool = match wish {
            Some(Value::String(name)) => name.clone(),
            _ => settings.client_tool.clone(),
        };
        Some(Self {
            agent: A2uiAgent::new(Arc::clone(agent), settings.clone()),
            client_tool,
        })
    }
}
