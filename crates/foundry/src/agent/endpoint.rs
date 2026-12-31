//! The own address of an agent, as the portal of Foundry shows it.

use agent_framework_core::types::Result;

use crate::project::wrong;

const END: &str = "/endpoint/protocols/openai";

/// The parts of the address of an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentEndpoint {
    /// The address of the project.
    pub project: String,
    /// The name of the agent in the project.
    pub agent: String,
}

impl AgentEndpoint {
    /// Reads an address like `https://name.services.ai.azure.com/api/projects/project/agents/agent/endpoint/protocols/openai`.
    ///
    /// Upper case in the fixed parts, a slash at the end, a query and a fragment do not count.
    ///
    /// # Errors
    ///
    /// The address has another form. The text does not repeat the address, because a query can hold a secret.
    pub fn parse(address: &str) -> Result<Self> {
        let path = address.split(['?', '#']).next().unwrap_or_default();
        let path = path.trim().trim_end_matches('/');
        let head = without_end(path, END).ok_or_else(|| unusable("does not end with '", END))?;
        let (head, agent) = head.rsplit_once('/').unwrap_or_default();
        let project = without_end(head, "/agents");
        let project = project.ok_or_else(|| unusable("has no part '", "/agents/<name>"))?;
        // The project adds its own rules for the start of the address.
        if !project.contains("://") || project.ends_with('/') {
            return Err(unusable("has no project before '", "/agents/"));
        }
        let is_letter = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
        if agent.trim_matches('.').is_empty() || !agent.bytes().all(is_letter) {
            return Err(unusable("has no usable name after '", "/agents/"));
        }
        Ok(Self {
            project: project.to_owned(),
            agent: agent.to_owned(),
        })
    }
}

/// The text before this end, in upper or lower case.
fn without_end<'a>(text: &'a str, end: &str) -> Option<&'a str> {
    let place = text.len().checked_sub(end.len())?;
    let (head, tail) = text.split_at_checked(place)?;
    tail.eq_ignore_ascii_case(end).then_some(head)
}

fn unusable(problem: &str, part: &str) -> agent_framework_core::types::Error {
    wrong(format!(
        "The endpoint of the agent {problem}{part}'. It has the form \
         'https://<host>/api/projects/<project>/agents/<name>/endpoint/protocols/openai'. For the address of a project, use \
         'project_endpoint' and 'agent_name'."
    ))
}
