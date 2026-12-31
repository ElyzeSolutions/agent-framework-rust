//! One agent server behind the screen.

use std::sync::Arc;

use agent_framework_core::Secret;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{HttpTransport, Transport};
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};

use crate::EntityKind;
use crate::json::Json as _;

/// An agent or workflow that the program names itself, for a server that has no list of them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct KnownEntity {
    /// The id at its server.
    pub id: String,
    /// The name for a person. It is the id at the start.
    pub name: String,
    /// What it is for.
    pub description: Option<String>,
    /// Agent or workflow. It is an agent at the start.
    pub kind: EntityKind,
    /// The name of its framework. It is `agent_framework` at the start.
    pub framework: String,
}

impl KnownEntity {
    /// An agent with this id.
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            description: None,
            kind: EntityKind::Agent,
            framework: "agent_framework".to_owned(),
        }
    }

    /// Says what it is for.
    #[must_use]
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// Sets the name for a person.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Says that it is a workflow.
    #[must_use]
    pub const fn workflow(mut self) -> Self {
        self.kind = EntityKind::Workflow;
        self
    }

    /// Sets the name of its framework.
    #[must_use]
    pub fn framework(mut self, name: impl Into<String>) -> Self {
        self.framework = name.into();
        self
    }
}

/// An agent server. Its entities get its name and a slash before their id.
///
/// It needs the Responses API and the Conversations API of `OpenAI`. A server of this package has also a list of its entities. For
/// another one, name them with [`Backend::entity`].
#[derive(Clone)]
pub struct Backend {
    pub(super) name: String,
    pub(super) transport: Arc<dyn Transport>,
    pub(super) token: Option<Secret>,
    pub(super) entities: Vec<KnownEntity>,
}

impl std::fmt::Debug for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backend")
            .field("name", &self.name)
            .field("entities", &self.entities)
            .finish_non_exhaustive()
    }
}

impl Backend {
    /// A server at this address, for example `http://localhost:8081`.
    ///
    /// # Errors
    ///
    /// The address is not one of a server.
    pub fn new(name: impl Into<String>, address: &str) -> Result<Self> {
        let wrong = "The address of a backend must begin with http:// or https://.";
        let is_web = ["http://", "https://"].iter().any(|start| {
            address
                .get(..start.len())
                .is_some_and(|it| it.eq_ignore_ascii_case(start))
        });
        if !is_web || address.contains(['?', '#']) {
            return Err(Error::new(ErrorKind::InvalidValue, wrong));
        }
        let transport = HttpTransport::new(address)
            .map_err(|error| Error::new(ErrorKind::InvalidValue, wrong).with_source(error))?;
        Self::with_transport(name, transport)
    }

    /// Uses this way to the server.
    ///
    /// # Errors
    ///
    /// The name is empty, or it begins or ends with a slash.
    pub fn with_transport(
        name: impl Into<String>,
        transport: impl Transport + 'static,
    ) -> Result<Self> {
        let name = name.into();
        if name.is_empty() || name.starts_with('/') || name.ends_with('/') {
            let text = "A backend needs a name that does not begin or end with a slash.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(Self {
            name,
            transport: Arc::new(transport),
            token: None,
            entities: Vec::new(),
        })
    }

    /// The server needs this token. It goes to no other server.
    #[must_use]
    pub fn token(mut self, token: impl Into<Secret>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Names an entity of the server. Then nobody asks the server for its list.
    #[must_use]
    pub fn entity(mut self, entity: KnownEntity) -> Self {
        self.entities.push(entity);
        self
    }

    /// The entities that the program named.
    pub(super) fn named(&self) -> Vec<Value> {
        let row = |entity: &KnownEntity| {
            json!({
                "id": format!("{}/{}", self.name, entity.id),
                "type": entity.kind.as_str(),
                "name": entity.name,
                "description": entity.description,
                "framework": entity.framework,
                "_original_id": entity.id,
                "_backend": self.name,
            })
        };
        self.entities.iter().map(row).collect()
    }

    /// The entities of an answer of the server, with the name of the server before their ids.
    pub(super) fn listed(&self, answer: Value) -> Vec<Value> {
        let Value::Object(mut answer) = answer else {
            return Vec::new();
        };
        let Some(Value::Array(rows)) = answer.remove("entities") else {
            return Vec::new();
        };
        let rows = rows.into_iter().filter(Value::is_object).map(|mut row| {
            let id = row.at("id").as_str().or_else(|| row.at("name").as_str());
            if let Some(id) = id.map(str::to_owned) {
                row.set("id", format!("{}/{id}", self.name).into());
                row.set("_original_id", id.into());
                row.set("_backend", self.name.clone().into());
            }
            row
        });
        rows.collect()
    }
}

/// The server for an id with the name of a server before it, and the id at this server. The longest name wins.
pub(super) fn find(all: &[Arc<Backend>], id: &str) -> Option<(Arc<Backend>, String)> {
    let fits = all.iter().filter_map(|backend| {
        let rest = id.strip_prefix(&backend.name)?.strip_prefix('/')?;
        Some((backend, rest))
    });
    let (backend, rest) = fits.max_by_key(|(backend, _)| backend.name.len())?;
    Some((Arc::clone(backend), rest.to_owned()))
}

/// The same for the path of an address. The rest keeps each letter as the caller wrote it, for example `%2F`.
pub(super) fn find_path(all: &[Arc<Backend>], path: &str) -> Option<(Arc<Backend>, String)> {
    let ends = path.char_indices().filter_map(|(place, letter)| {
        let rest = path.get(place..)?;
        let length = match letter {
            '/' => 1,
            '%' if rest.get(..3)?.eq_ignore_ascii_case("%2f") => 3,
            _ => return None,
        };
        Some((path.get(..place)?, rest.get(length..)?))
    });
    let mut fits = ends.filter_map(|(name, rest)| {
        let name = percent_decode_str(name).decode_utf8().ok()?;
        let backend = all.iter().find(|backend| backend.name == name)?;
        Some((backend, rest))
    });
    // The last one has the longest name.
    let (backend, rest) = fits.next_back()?;
    Some((Arc::clone(backend), rest.to_owned()))
}

/// A path for a server. A part such as `..` could leave the interface that this server passes on, so it is refused.
pub(super) fn safe_path(start: &str, rest: &str) -> Option<String> {
    let is_step = |part: &str| {
        // A server that reads `%2F` as a slash would find a step behind it. A `%5C` is a letter of a name.
        let part = percent_decode_str(part).collect::<Vec<u8>>();
        let mut steps = part.split(|byte| *byte == b'/');
        steps.any(|step| matches!(step, b"." | b".."))
    };
    if rest.is_empty() {
        return Some(start.to_owned());
    }
    // Some programs read a `\` as a `/`.
    let rest = rest.replace('\\', "%5C");
    let is_wrong = rest.split('/').any(is_step) || rest.contains(['?', '#']);
    (!is_wrong).then(|| format!("{start}/{rest}"))
}
