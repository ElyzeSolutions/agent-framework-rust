//! Agents one after the other, as one agent.

use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::Error;
use agent_framework_workflows::{AgentExecutor, WorkflowBuilder};
use versus::Workflow;

use crate::tools::ToolLog;
use crate::{Failure, agent};

/// A new workflow with new agents. The last agent gives the answer.
pub(crate) fn build(
    spec: &Workflow,
    url: &str,
    log: &ToolLog,
    telemetry: Option<&Telemetry>,
) -> Result<Arc<dyn Agent>, Failure> {
    let failed = |error: Error| error.to_string();
    let mut executors = Vec::new();
    for one in &spec.agents {
        let one = AgentExecutor::new(Arc::new(agent::build(one, url, log)?));
        executors.push(one.build().map_err(failed)?);
    }
    let (Some(first), Some(last)) = (executors.first(), executors.last()) else {
        return Err("a workflow needs an agent".to_owned());
    };
    let mut builder = WorkflowBuilder::new(first)
        .name(&spec.name)
        .chain(&executors)
        .output_from([last]);
    if let Some(telemetry) = telemetry {
        builder = builder.telemetry(telemetry.clone());
    }
    let workflow = builder.build().map_err(failed)?;
    Ok(Arc::new(workflow.as_agent().build().map_err(failed)?))
}
