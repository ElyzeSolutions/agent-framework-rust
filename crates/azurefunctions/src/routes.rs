//! The addresses of the functions.

use std::io;
use std::path::Path;

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use serde_json::Value;

/// The folder of the app, as the host names it.
const FOLDER: &str = "AzureWebJobsScriptRoot";

/// All signs that end a part of a path or have another meaning in it.
const PART: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// The start of each address, without a slash at its ends. Read it one time: the host does not read `host.json` again, too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutePrefix(String);

impl Default for RoutePrefix {
    /// The one of Azure Functions: `api`.
    fn default() -> Self {
        Self("api".to_owned())
    }
}

impl RoutePrefix {
    /// This text without the slashes at its ends. It can be empty.
    #[must_use]
    pub fn new(prefix: &str) -> Self {
        Self(prefix.trim_matches('/').to_owned())
    }

    /// The prefix in the `host.json` of the running app. Without one, it is `api`.
    #[must_use]
    pub fn of_this_app() -> Self {
        let folder = std::env::var_os(FOLDER).filter(|folder| !folder.is_empty());
        Self::in_folder(folder.as_deref().map_or(Path::new("."), Path::new))
    }

    /// The prefix in the `host.json` of this folder. Without one, or when nobody can read it, it is `api`.
    #[must_use]
    pub fn in_folder(folder: &Path) -> Self {
        match std::fs::read_to_string(folder.join("host.json")) {
            Ok(text) => Self::in_host_json(&text),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(kind = ?error.kind(), "host.json cannot be read, the routes start with api");
                }
                Self::default()
            }
        }
    }

    fn in_host_json(text: &str) -> Self {
        // Some editors on Windows write a mark before the first sign.
        let text = text.trim_start_matches('\u{feff}');
        let Ok(config) = serde_json::from_str::<Value>(text) else {
            tracing::warn!("host.json is no JSON, the routes start with api");
            return Self::default();
        };
        let prefix = config.pointer("/extensions/http/routePrefix");
        prefix
            .and_then(Value::as_str)
            .map_or_else(Self::default, Self::new)
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The address of the functions of one workflow.
///
/// The names and ids go into the address with an escape for each sign that has another meaning there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRoutes {
    start: String,
}

impl WorkflowRoutes {
    /// The addresses below this server, for example `https://example.com`.
    #[must_use]
    pub fn new(server: &str, prefix: &RoutePrefix, workflow: &str) -> Self {
        let server = server.trim_end_matches('/');
        let slash = if prefix.0.is_empty() { "" } else { "/" };
        let workflow = part(workflow);
        Self {
            start: format!("{server}{slash}{}/workflow/{workflow}", prefix.0),
        }
    }

    /// The addresses below the server that got this request. The host used its own prefix in it.
    #[must_use]
    pub fn of_request(url: &str, workflow: &str) -> Self {
        let (server, prefix) = split_request_url(url);
        Self::new(&server, &prefix, workflow)
    }

    /// Where a person sends the answer to a question.
    #[must_use]
    pub fn respond(&self, instance: &str, request: &str) -> String {
        let (start, instance, request) = (&self.start, part(instance), part(request));
        format!("{start}/respond/{instance}/{request}")
    }

    /// As [`Self::respond`], with the text `{requestId}` in the place of the question.
    #[must_use]
    pub fn respond_template(&self, instance: &str) -> String {
        format!("{}/respond/{}/{{requestId}}", self.start, part(instance))
    }

    /// Where a caller sees how far a run is.
    #[must_use]
    pub fn status(&self, instance: &str) -> String {
        format!("{}/status/{}", self.start, part(instance))
    }
}

fn part(text: &str) -> impl std::fmt::Display + '_ {
    utf8_percent_encode(text, PART)
}

/// The server and the prefix of the address of a request to a workflow.
///
/// The query is not in the result: it can have the key of the function. An address without a server comes back without its query.
#[must_use]
pub fn split_request_url(url: &str) -> (String, RoutePrefix) {
    let url = url.split(['?', '#']).next().unwrap_or_default();
    let parts = url.split_once("://").and_then(|(scheme, rest)| {
        let end = rest.find('/').unwrap_or(rest.len());
        let (server, path) = rest.split_at(end);
        // A name and a password in the address do not go on.
        let server = server.rsplit('@').next().unwrap_or_default();
        (!scheme.is_empty() && !server.is_empty()).then(|| (format!("{scheme}://{server}"), path))
    });
    let Some((server, path)) = parts else {
        return (url.trim_end_matches('/').to_owned(), RoutePrefix::new(""));
    };
    let prefix = path.find("/workflow/").and_then(|end| path.get(..end));
    (server, RoutePrefix::new(prefix.unwrap_or_default()))
}
