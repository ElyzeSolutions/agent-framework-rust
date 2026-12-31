//! Labels for the tools, the prompts and the skills of MCP servers.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::{Content, JsonMap, Raw, Result};
use agent_framework_mcp::{McpServerBuilder, RemoteTool, SECURITY_META, ServerAnswer, ServerGuard};
use agent_framework_skills::{LOAD_SKILL, READ_SKILL_RESOURCE};
use serde_json::{Value, json};

use crate::claim::{self, SECURITY_LABEL};
use crate::policy::{ACCEPTS_UNTRUSTED, CONFIDENTIALITY, MAX_CONFIDENTIALITY, SOURCE_INTEGRITY};
use crate::{Confidentiality, Integrity, Label, PRINCIPALS, Principals, Security, combine};

/// The name of a tool on its server, in the properties of the tool.
const REMOTE_NAME: &str = "_mcp_remote_name";
const SERVER_POLICY: &str = "_mcp_server_ifc_policy";
const META: &str = "_meta";

/// What the labels in the answers of a server count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ServerLabels {
    /// Nothing.
    Ignore,
    /// They can make a label only stricter.
    #[default]
    Restrict,
    /// A correct label takes the place of the one of the program. This is only for a server that the program trusts to say who wrote a
    /// text and who may read it.
    Authoritative,
}

impl ServerLabels {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Ignore => "ignore",
            Self::Restrict => "restrict",
            Self::Authoritative => "authoritative",
        }
    }
}

/// The labels of an MCP server for a [`LabelTracker`](crate::LabelTracker) and a [`PolicyEnforcer`](crate::PolicyEnforcer).
///
/// Without more settings, each result is untrusted, and only public data may go to the server. The hints of a server can make this
/// stricter, but never looser. The skills of the server get the same labels.
///
/// A label of the server that is wrong, not complete or too large makes the result untrusted, and nobody may read it.
///
/// ```
/// use agent_framework_mcp::McpServer;
/// use agent_framework_security::{Confidentiality, Integrity, McpLabels};
///
/// let labels = McpLabels::new().tool("read_wiki", Integrity::Trusted, Confidentiality::Private);
/// let server = labels.protect(McpServer::http("wiki", "https://mcp.example/")).build()?;
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct McpLabels {
    integrity: Integrity,
    confidentiality: Option<Confidentiality>,
    persons: Option<Principals>,
    tools: BTreeMap<String, (Integrity, Option<Confidentiality>)>,
    has_limit: bool,
    server_labels: ServerLabels,
}

impl Default for McpLabels {
    fn default() -> Self {
        Self::new()
    }
}

impl McpLabels {
    /// Untrusted results, public data to the server, and labels of the server that make results only stricter.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            integrity: Integrity::Untrusted,
            confidentiality: None,
            persons: None,
            tools: BTreeMap::new(),
            has_limit: true,
            server_labels: ServerLabels::Restrict,
        }
    }

    /// Who can have written the results. A tool that says that it works with an open world stays untrusted.
    #[must_use]
    pub const fn integrity(mut self, integrity: Integrity) -> Self {
        self.integrity = integrity;
        self
    }

    /// Who may read the results. Without it the default of the tracker counts.
    #[must_use]
    pub const fn confidentiality(mut self, confidentiality: Confidentiality) -> Self {
        self.confidentiality = Some(confidentiality);
        self
    }

    /// The results are for these persons, and the server may get data of these persons where the limit of a tool allows it.
    #[must_use]
    pub fn only_for(mut self, principals: Principals) -> Self {
        self.confidentiality = Some(Confidentiality::UserIdentity);
        self.persons = Some(principals);
        self
    }

    /// Sets the labels of one tool or prompt in place of the hints of the server. `name` is the name that the server uses. `limit` is the
    /// most confidential data that may go to it. `None` is no limit.
    #[must_use]
    pub fn tool(
        mut self,
        name: impl Into<String>,
        integrity: Integrity,
        limit: impl Into<Option<Confidentiality>>,
    ) -> Self {
        self.tools.insert(name.into(), (integrity, limit.into()));
        self
    }

    /// Lets data of each confidentiality go to all tools of the server.
    #[must_use]
    pub const fn without_limit(mut self) -> Self {
        self.has_limit = false;
        self
    }

    /// What the labels in the answers of the server count.
    #[must_use]
    pub const fn server_labels(mut self, labels: ServerLabels) -> Self {
        self.server_labels = labels;
        self
    }

    /// Gives all tools, prompts and skills of a server these labels, also the ones that the server adds later.
    ///
    /// A program that asks for plain data gets no label with it: `get_prompt` gives a text, and `call_tool_raw` and `read_resource` give
    /// the JSON of the server.
    pub fn protect(&self, server: McpServerBuilder) -> McpServerBuilder {
        server.guard(Arc::new(self.clone()))
    }

    /// The integrity of the results and the limit for the arguments.
    fn policy(&self, remote: &RemoteTool) -> (Integrity, Option<Confidentiality>) {
        if let Some(own) = self.tools.get(remote.remote_name()) {
            return *own;
        }
        // Only this hint makes something stricter. All others would ask for more trust.
        let hint = remote
            .annotations()
            .and_then(|hints| hints.get("openWorldHint"));
        let integrity = if hint == Some(&Value::Bool(true)) {
            Integrity::Untrusted
        } else {
            self.integrity
        };
        (integrity, Some(Confidentiality::Public))
    }

    /// What the program says about an answer.
    fn local(&self, remote: Option<&RemoteTool>) -> Label {
        let integrity = remote.map_or(self.integrity, |remote| self.policy(remote).0);
        let label = Label::new(integrity, self.confidentiality.unwrap_or_default());
        match &self.persons {
            Some(persons) if label.confidentiality == Confidentiality::UserIdentity => {
                label.only_for(persons)
            }
            _ => label,
        }
    }

    /// The label of an answer, and whether it takes the place of the one of the program.
    fn label(&self, answer: ServerAnswer<'_>) -> (Label, bool) {
        let local = self.local(answer.remote);
        let Some(said) = answer.label else {
            return (local, false);
        };
        match (self.server_labels, read(said)) {
            (ServerLabels::Ignore, _) => (local, false),
            (ServerLabels::Authoritative, Some(label)) => (label, true),
            (ServerLabels::Restrict, Some(label)) => (combine([&local, &label]), false),
            (_, None) => {
                let source = ("source".to_owned(), "invalid_mcp_ifc".into());
                let wrong = Label::strictest().with_metadata(JsonMap::from_iter([source]));
                (combine([&local, &wrong]), false)
            }
        }
    }
}

/// Reads the label of a server. `None`: it is wrong, or it was too large to keep.
fn read(said: &Value) -> Option<Label> {
    if said.get("retained") != Some(&Value::Bool(true)) {
        return None;
    }
    let ifc = said.get("meta")?.get("ifc")?;
    let label = claim::complete(ifc)?;
    if label.confidentiality != Confidentiality::UserIdentity {
        return Some(label);
    }
    let principals = Principals::read(ifc.get("principals")?).ok()?;
    Some(label.only_for(&principals))
}

/// The persons of the answer of a server, on each content of it. It is a Rust value in the raw values of the content, so no text, no
/// server and no file of a session can make one.
struct ServerPersons(Label);

/// Joins the persons that a server named. A tool of the program can ask a server and give its contents back.
pub(crate) fn with_persons(label: Label, content: &Content) -> Label {
    let persons = content.raw.all::<ServerPersons>();
    persons.fold(label, |label, ServerPersons(known)| {
        combine([&label, known])
    })
}

/// True when the call is one of this tool, and not of a tool of the program that asks the server while it works.
fn is_own(security: &Security, remote: Option<&RemoteTool>) -> bool {
    let tool = &security.tool;
    match remote {
        Some(remote) => {
            let name = tool.spec().additional_properties.get(REMOTE_NAME);
            name.and_then(Value::as_str) == Some(remote.remote_name())
        }
        None => [LOAD_SKILL, READ_SKILL_RESOURCE].contains(&tool.name()),
    }
}

impl ServerGuard for McpLabels {
    fn describe(&self, remote: &RemoteTool, properties: &mut JsonMap) {
        let (integrity, limit) = self.policy(remote);
        let mut set = |key: &str, value: Value| properties.insert(key.to_owned(), value);
        set(SOURCE_INTEGRITY, integrity.as_str().into());
        set(ACCEPTS_UNTRUSTED, false.into());
        set(SERVER_POLICY, self.server_labels.as_str().into());
        if let Some(confidentiality) = self.confidentiality {
            set(CONFIDENTIALITY, confidentiality.as_str().into());
        }
        if let Some(persons) = &self.persons {
            set(PRINCIPALS, persons.to_value());
        }
        match limit.filter(|_| self.has_limit) {
            Some(limit) => {
                set(MAX_CONFIDENTIALITY, limit.as_str().into());
            }
            None => {
                properties.remove(MAX_CONFIDENTIALITY);
            }
        }
    }

    fn answer(&self, answer: ServerAnswer<'_>, contents: &mut Result<Vec<Content>>) {
        let (label, is_authority) = self.label(answer);
        let security = answer.context.and_then(Security::of);
        let is_own = security.is_some_and(|security| is_own(security, answer.remote));
        // A tool of the program gives its own label to what it makes of this answer. But it cannot know the persons.
        let is_for_persons = label.confidentiality == Confidentiality::UserIdentity;
        let persons = is_for_persons.then(|| Label {
            integrity: Integrity::Trusted,
            ..label.only_facts()
        });
        for content in contents.iter_mut().flatten() {
            if let Some(persons) = &persons {
                content.raw.append(Raw::new(ServerPersons(persons.clone())));
            }
            let properties = &mut content.additional_properties;
            properties.remove(META);
            properties.remove(SECURITY_META);
            let claim = properties.remove(SECURITY_LABEL);
            let label =
                claim.map_or_else(|| label.clone(), |claim| claim::restrict(&label, &claim));
            properties.insert(SECURITY_LABEL.to_owned(), json!(label));
            if let Some(security) = security.filter(|_| is_own && is_authority) {
                security.labels.set_foreign(content, label);
            }
        }
        let Some(security) = security else { return };
        if !is_own {
            if let Some(persons) = persons {
                security.labels.restrict(persons);
            }
        } else if !is_authority {
            security.labels.restrict(label);
        } else if contents.is_err() {
            security.labels.fail(label);
        }
    }
}
