//! Reads definitions from a project and publishes them.

use std::collections::BTreeMap;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_transport::encoded;
use http::Method;
use serde_json::Value;

use super::FoundryAgentDefinition;
use crate::agent::{FoundryAgentClient, check_name};
use crate::project::FoundryProject;

/// The version of the API of the project.
const API: &str = "api-version=v1";

/// What people read about a version of an agent.
#[derive(Debug, Clone, Default)]
pub struct AgentNotes {
    /// What the agent is for.
    pub description: Option<String>,
    /// Up to 16 texts of the program. A key has at most 64 characters, and a value 512.
    pub metadata: BTreeMap<String, String>,
}

/// A version of an agent in a project. A version never changes.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct AgentVersion {
    /// The name of the agent.
    pub name: String,
    /// The version, for example `3`.
    pub version: String,
    /// What the agent is.
    pub definition: FoundryAgentDefinition,
}

impl FoundryProject {
    /// Makes a new version of an agent, and the agent itself when the project has none with this name.
    ///
    /// The new version is the newest one: from now on it answers each program that names no version.
    ///
    /// # Errors
    ///
    /// No agent can have this name, the project does not answer, or it refuses the definition.
    pub async fn publish_agent(
        &self,
        name: &str,
        definition: &FoundryAgentDefinition,
        notes: &AgentNotes,
    ) -> Result<AgentVersion> {
        check_name(name)?;
        let mut body = JsonMap::new();
        body.insert("definition".to_owned(), definition.to_json().clone().into());
        if let Some(description) = &notes.description {
            body.insert("description".to_owned(), description.as_str().into());
        }
        if !notes.metadata.is_empty() {
            let metadata = notes.metadata.iter();
            let metadata: JsonMap = metadata
                .map(|(key, value)| (key.clone(), value.as_str().into()))
                .collect();
            body.insert("metadata".to_owned(), metadata.into());
        }
        let path = format!("agents/{name}/versions?{API}");
        let made = self
            .call(Method::POST, &path, Some(&body.into()), &[])
            .await?;
        version_of(made)
    }

    /// Reads one version of an agent. Without a version, or with `latest`, it is the newest one.
    ///
    /// # Errors
    ///
    /// No agent can have this name, the project does not answer, or it has no such agent.
    pub async fn agent_version(&self, name: &str, version: Option<&str>) -> Result<AgentVersion> {
        check_name(name)?;
        let version = version.map(str::trim);
        let pinned = version.filter(|it| !it.is_empty() && !it.eq_ignore_ascii_case("latest"));
        if let Some(version) = pinned {
            let version = encoded(version);
            let path = format!("agents/{name}/versions/{version}?{API}");
            return version_of(self.call(Method::GET, &path, None, &[]).await?);
        }
        let path = format!("agents/{name}?{API}");
        let mut agent = self.call(Method::GET, &path, None, &[]).await?;
        let latest = agent.pointer_mut("/versions/latest");
        version_of(latest.map_or(Value::Null, Value::take))
    }
}

impl FoundryAgentClient {
    /// The definition of this agent. When the program gave none, the project gives the one of the version, or the newest one.
    ///
    /// # Errors
    ///
    /// The project does not answer, or it has no such agent.
    pub async fn definition(&self) -> Result<FoundryAgentDefinition> {
        if let Some(known) = self.known_definition() {
            return Ok(known.clone());
        }
        let found = self
            .project()
            .agent_version(self.agent_name(), self.agent_version());
        Ok(found.await?.definition)
    }
}

fn version_of(mut json: Value) -> Result<AgentVersion> {
    let text = |name: &str| {
        let text = json.get(name).and_then(Value::as_str);
        text.filter(|text| !text.is_empty()).map(str::to_owned)
    };
    let (name, version) = (text("name"), text("version"));
    let definition = json.get_mut("definition").map(Value::take);
    let (Some(name), Some(version), Some(Value::Object(definition))) = (name, version, definition)
    else {
        let text = "The Foundry project gave a version of an agent without its name, its version or its definition.";
        return Err(Error::new(ErrorKind::IntegrationInvalidResponse, text));
    };
    let definition = FoundryAgentDefinition::from_json(definition)?;
    Ok(AgentVersion {
        name,
        version,
        definition,
    })
}
