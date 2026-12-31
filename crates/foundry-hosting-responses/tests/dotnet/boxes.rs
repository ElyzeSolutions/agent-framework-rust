//! Agents and callers for the tests with toolboxes.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message};
use agent_framework_core::{Agent, AgentInfo, AgentSetup, AgentStream, RunRequest};
use agent_framework_foundry::toolbox::FoundryToolbox;
use agent_framework_foundry_hosting_responses::ResponsesHost;
use tokio::sync::Barrier;

use crate::support::models::shared;
use crate::support::{Caller, host_of};
use crate::toolboxes::{CALL_ID, invoke};

/// An agent of the program that calls each tool of its run one time. A clone is the same agent.
#[derive(Clone)]
pub struct Eager {
    info: AgentInfo,
    calls_tools: bool,
    /// Runs that must work at the same time.
    meeting: Option<Arc<Barrier>>,
    seen: Arc<Mutex<Vec<Vec<String>>>>,
}

impl Eager {
    pub fn new() -> Self {
        Self {
            info: AgentInfo {
                id: "eager".into(),
                name: None,
                description: None,
            },
            calls_tools: true,
            meeting: None,
            seen: Arc::default(),
        }
    }

    /// It only looks at its tools.
    pub fn looking() -> Self {
        Self {
            calls_tools: false,
            ..Self::new()
        }
    }

    /// Each run waits until this number of runs works.
    pub fn meeting(count: usize) -> Self {
        Self {
            meeting: Some(Arc::new(Barrier::new(count))),
            ..Self::new()
        }
    }

    /// The names of the tools of each run.
    pub fn seen(&self) -> Vec<Vec<String>> {
        self.seen.lock().unwrap().clone()
    }
}

/// A run with this tool fails.
pub const BROKEN: &str = "broken_tool";

impl Agent for Eager {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn setup(&self) -> Option<AgentSetup> {
        Some(AgentSetup::default())
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let agent = self.clone();
        AgentStream::generate(move |_| async move {
            let tools = &request.options.tools;
            let names: Vec<_> = tools.iter().map(|tool| tool.name().to_owned()).collect();
            let is_broken = names.iter().any(|name| name == BROKEN);
            agent.seen.lock().unwrap().push(names);
            if let Some(meeting) = &agent.meeting {
                meeting.wait().await;
            }
            if is_broken {
                return Err(Error::new(ErrorKind::Agent, "the agent fails"));
            }
            for tool in tools.iter().filter(|_| agent.calls_tools) {
                invoke(tool, &request.values)
                    .await
                    .map_err(|error| Error::new(ErrorKind::Agent, format!("{error:?}")))?;
            }
            Ok(AgentResponse::new(vec![Message::assistant("done")]))
        })
    }
}

/// A host for this agent with these toolboxes.
pub fn host_with(
    agent: impl Agent + 'static,
    toolboxes: impl IntoIterator<Item = FoundryToolbox>,
) -> ResponsesHost {
    host_of(shared(agent)).offer_toolboxes(toolboxes)
}

/// Somebody whose requests have this id of a call.
pub fn calling(caller: &Caller, call_id: &str) -> Caller {
    caller.as_user("user").with_header(CALL_ID, call_id)
}
