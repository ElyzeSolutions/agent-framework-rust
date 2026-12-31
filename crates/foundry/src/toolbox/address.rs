//! Where a toolbox is, and what it is called.

use agent_framework_core::Environment;
use agent_framework_core::types::Result;
use http::Uri;

use crate::project::wrong;

/// Only these hosts get the token and the headers of the platform.
const HOSTS: [&str; 2] = [".services.ai.azure.com", ".cognitiveservices.azure.com"];

/// The address of the environment.
pub(super) fn from_environment(environment: &Environment) -> Result<String> {
    if let Some(endpoint) = environment.get("TOOLBOX_ENDPOINT") {
        if endpoint.is_empty() {
            return Err(wrong("TOOLBOX_ENDPOINT is set but empty."));
        }
        return Ok(endpoint);
    }
    let filled = |name| environment.get(name).filter(|text| !text.is_empty());
    let (Some(project), Some(name)) = (filled("FOUNDRY_PROJECT_ENDPOINT"), filled("TOOLBOX_NAME"))
    else {
        return Err(wrong(
            "Pass 'endpoint', or set TOOLBOX_ENDPOINT, or set both FOUNDRY_PROJECT_ENDPOINT and TOOLBOX_NAME to build the \
             toolbox MCP endpoint.",
        ));
    };
    of_project(&project, &name)
}

/// The address of a toolbox in a project.
pub(super) fn of_project(project: &str, name: &str) -> Result<String> {
    let is_safe = |letter: char| letter.is_ascii_alphanumeric() || "._~-".contains(letter);
    if matches!(name, "" | "." | "..") || !name.chars().all(is_safe) {
        return Err(wrong(
            "The name of a toolbox (TOOLBOX_NAME) must be a single URL path segment without reserved characters.",
        ));
    }
    let project = project.trim_end_matches('/');
    Ok(format!("{project}/toolboxes/{name}/mcp?api-version=v1"))
}

/// Refuses an address that must not get the token.
pub(super) fn check(endpoint: &str) -> Result<()> {
    let is_foundry = endpoint.parse::<Uri>().is_ok_and(|address| {
        let host = address.host().unwrap_or_default();
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let has_login = address
            .authority()
            .is_some_and(|authority| authority.as_str().contains('@'));
        address.scheme_str() == Some("https")
            && !has_login
            && HOSTS.iter().any(|end| host.ends_with(end))
    });
    if is_foundry {
        return Ok(());
    }
    Err(wrong(
        "The Foundry toolbox endpoint must be an HTTPS URL on a Foundry host (*.services.ai.azure.com, \
         *.cognitiveservices.azure.com) because it receives the agent's Microsoft Entra token and platform request headers. Set \
         allow_non_foundry_endpoint only for an endpoint you trust with them.",
    ))
}

/// The name in an address like `.../toolboxes/<name>/mcp` or `.../toolboxes/<name>/versions/<n>/mcp`.
pub(super) fn name_in(endpoint: &str) -> &str {
    let path = endpoint.split(['?', '#']).next().unwrap_or_default();
    let mut parts = path.split('/').skip_while(|part| *part != "toolboxes");
    let name = parts.nth(1).filter(|name| !name.is_empty());
    name.unwrap_or("toolbox")
}
