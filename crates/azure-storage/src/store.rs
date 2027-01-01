//! The store of the sessions.

use std::fmt;
use std::sync::Arc;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::telemetry::{UserAgent, features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Session, Settings};
use agent_framework_hosting::Turns;
use agent_framework_transport::{Login, ScopedToken, Transport, open};
use http::HeaderMap;
use http::header::{HeaderValue, USER_AGENT};

use crate::blobs::{Blobs, LONGEST_SESSION, Read, Replace, Tag, Written};
use crate::credential::{BlobCredential, Kind, STORAGE_SCOPE, Signed, check_address};
use crate::name::{blob_name, check_container, invalid, prefix};

/// How often a save looks for its own earlier write. Each time needs a save that somebody dropped.
const MOST_ROUNDS: usize = 4;

/// Keeps each session as one JSON blob. The names of the blobs are the ones of the .NET version, with hashes of the owners.
///
/// The key must have the owner `agent`; an [`AgentState`](agent_framework_hosting::AgentState) sets it. All owners of the key are a
/// part of the name, so another owner has another blob.
///
/// A save replaces only the version that the [`Session`] was loaded from, or that it wrote before. When another process saved or
/// removed the session after that, the save fails with [`SessionChanged`] and changes nothing. A session that no store loaded can
/// only make a new blob. To take over an existing key, load it first or delete it.
#[derive(Clone)]
pub struct BlobSessionStore {
    blobs: Blobs,
    prefix: String,
    creates_container: bool,
    turns: Arc<Turns<String>>,
}

/// The names of containers are often names of customers, so none is shown.
impl fmt::Debug for BlobSessionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlobSessionStore")
            .field("creates_container", &self.creates_container)
            .finish_non_exhaustive()
    }
}

/// Somebody else saved or removed the session after it was loaded, so it was not saved. Load it again to continue.
///
/// It is the source of the error of [`save`](SessionStore::save). A [`delete`](SessionStore::delete) has it too, when somebody saves
/// the session at the same time: the newer session stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionChanged;

impl fmt::Display for SessionChanged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the stored session is not the version that was loaded")
    }
}

impl std::error::Error for SessionChanged {}

/// What a session knows about its blob.
#[derive(Clone, Default)]
struct Known {
    /// The version that it has.
    tag: Option<Tag>,
    /// The saves after this version without an answer. Somebody dropped them, and nobody knows if they happened.
    open: Vec<String>,
}

impl BlobSessionStore {
    /// Uses a container of a storage account, for example `https://<account>.blob.core.windows.net`.
    ///
    /// # Errors
    ///
    /// The address or the name of the container is not possible. A token needs an address with `https`.
    pub fn connect(address: &str, container: &str, credential: BlobCredential) -> Result<Self> {
        let base = check_address(address, &credential)?;
        let http = open(address, None).map_err(|error| {
            let text = "The address of the storage account is not possible.";
            invalid(text).with_source(error)
        })?;
        match credential.0 {
            Kind::Token(credential) => {
                let token = ScopedToken::new(credential, STORAGE_SCOPE);
                let login = Login::new(http, HeaderMap::new());
                Self::over(login.with_token(Arc::new(token)), container)
            }
            Kind::Key { account, key } => {
                Self::over(Signed::new(http, account, key, base), container)
            }
        }
    }

    /// Uses a transport of the program. It adds the credentials, and its paths start below the address of the account.
    ///
    /// # Errors
    ///
    /// The name of the container is not possible.
    pub fn over(transport: impl Transport + 'static, container: &str) -> Result<Self> {
        check_container(container)?;
        let mut headers = HeaderMap::new();
        UserAgent::new(&Settings::new("")).name_client(&mut headers);
        let user_agent = headers.remove(USER_AGENT);
        let user_agent = user_agent.unwrap_or(HeaderValue::from_static("agent-framework-rust"));
        Ok(Self {
            blobs: Blobs::new(Arc::new(transport), container.to_owned(), user_agent),
            prefix: String::new(),
            creates_container: true,
            turns: Arc::default(),
        })
    }

    /// Puts this text before the name of each blob, for example `prod/chat`. So several programs can share a container.
    ///
    /// # Errors
    ///
    /// The text is longer than 886 characters, or a part of it is empty, `.` or `..`.
    pub fn name_prefix(mut self, text: &str) -> Result<Self> {
        self.prefix = prefix(text)?;
        Ok(self)
    }

    /// Says if the first save makes a container that is missing. The default is true. With false, a missing container is an error.
    #[must_use]
    pub fn create_container(mut self, creates: bool) -> Self {
        self.creates_container = creates;
        self
    }

    fn name(&self, key: &SessionKey) -> Result<String> {
        Ok(format!("{}{}", self.prefix, blob_name(key)?))
    }

    async fn read(&self, key: &SessionKey) -> Result<Option<Session>> {
        mark_feature_used(features::SESSION_STORE);
        let name = self.name(key)?;
        let (body, tag) = match self.blobs.read(&name).await? {
            Read::Found { body, tag } => (body, tag),
            Read::NoBlob => return Ok(None),
            Read::NoContainer(_) if self.creates_container => return Ok(None),
            Read::NoContainer(error) => return Err(error),
        };
        // The error of the parser can show a part of the session.
        let session: Session = serde_json::from_slice(&body)
            .map_err(|_| Error::new(ErrorKind::Storage, "A stored session cannot be read."))?;
        let known = Known {
            tag: Some(tag),
            open: Vec::new(),
        };
        session.set_store_note(&self.blobs.place(&name), known);
        Ok(Some(session))
    }

    async fn write(&self, key: &SessionKey, session: &Session) -> Result<()> {
        mark_feature_used(features::SESSION_STORE);
        let name = self.name(key)?;
        // Two saves of one session: the second one needs the version of the first one.
        let _turn = self.turns.wait(&name).await;
        let body = serde_json::to_vec(session).map_err(|error| {
            Error::new(ErrorKind::Storage, "The session has no JSON form.").with_source(error)
        })?;
        if body.len() > LONGEST_SESSION {
            return Err(Error::new(
                ErrorKind::Storage,
                "The session is larger than 100 MiB, so it was not saved.",
            ));
        }
        // For example, lists in lists in lists. Nobody could load such a blob, or replace it after a load.
        if serde_json::from_slice::<Session>(&body).is_err() {
            return Err(Error::new(
                ErrorKind::Storage,
                "The session cannot be read back, so it was not saved. A value in it has perhaps too many levels.",
            ));
        }
        let place = self.blobs.place(&name);
        let mut known: Known = session.store_note(&place).unwrap_or_default();
        let id = uuid::Uuid::new_v4().simple().to_string();
        known.open.push(id.clone());
        // The caller can drop this save at each `await`. The next save must know then that this one can have happened.
        session.set_store_note(&place, known.clone());
        for _ in 0..MOST_ROUNDS {
            if let Some(tag) = self.put(&name, &body, known.tag.as_ref(), &id).await? {
                known = Known {
                    tag: Some(tag),
                    open: Vec::new(),
                };
                session.set_store_note(&place, known);
                return Ok(());
            }
            let Some(head) = self.blobs.head(&name).await? else {
                break;
            };
            let writer = head.save_id.as_ref();
            if !writer.is_some_and(|writer| known.open.contains(writer)) {
                break;
            }
            // It is an earlier write of this session, and nobody wrote after it.
            let is_done = writer == Some(&id);
            known.tag = Some(head.tag);
            if is_done {
                known.open.clear();
            }
            session.set_store_note(&place, known.clone());
            if is_done {
                return Ok(());
            }
        }
        let text = "The session was not saved: somebody else changed or removed it.";
        Err(Error::new(ErrorKind::Storage, text).with_source(SessionChanged))
    }

    /// One write. `None`: the blob is not the one of the tag.
    async fn put(
        &self,
        name: &str,
        body: &[u8],
        tag: Option<&Tag>,
        id: &str,
    ) -> Result<Option<Tag>> {
        let replace = || tag.map_or(Replace::Nothing, Replace::Version);
        let first = self.blobs.write(name, body, replace(), id).await?;
        let written = match first {
            // Somebody removed the container with the session.
            Written::NoContainer(_) if tag.is_some() => Written::Changed,
            Written::NoContainer(_) if self.creates_container => {
                self.blobs.create_container().await?;
                self.blobs.write(name, body, replace(), id).await?
            }
            other => other,
        };
        match written {
            Written::Done(tag) => Ok(Some(tag)),
            Written::Changed => Ok(None),
            Written::NoContainer(error) => Err(error),
        }
    }

    async fn remove(&self, key: &SessionKey) -> Result<()> {
        mark_feature_used(features::SESSION_STORE);
        let name = self.name(key)?;
        let _turn = self.turns.wait(&name).await;
        let Some(head) = self.blobs.head(&name).await? else {
            tracing::debug!("There was no session to remove from Azure Blob Storage.");
            return Ok(());
        };
        // A delete whose answer got lost is sent again. It must not remove a session that somebody saved in between.
        if self.blobs.delete(&name, &head.tag).await? {
            return Ok(());
        }
        let text = "The session was not removed: somebody else changed it at the same time.";
        Err(Error::new(ErrorKind::Storage, text).with_source(SessionChanged))
    }
}

impl SessionStore for BlobSessionStore {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        Box::pin(self.read(key))
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.write(key, session))
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.remove(key))
    }
}
