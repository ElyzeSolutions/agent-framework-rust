//! A blob service in memory. Its answers are the ones of Azurite 3.37, the emulator of Microsoft.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use agent_framework_agent::SessionKey;
use agent_framework_azure_storage::BlobSessionStore;
use agent_framework_core::Session;
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_transport::TransportRequest;
use http::{HeaderMap, HeaderValue, Method, StatusCode};

pub struct Blob {
    pub body: String,
    pub tag: String,
    pub save_id: String,
    pub content_type: String,
}

/// What happens with the next request of a method.
pub enum Trouble {
    /// The service does nothing, and this is the answer.
    Before(HttpReply),
    /// The service does the work, and this is the answer.
    After(HttpReply),
}

#[derive(Default)]
pub struct State {
    pub containers: BTreeMap<String, BTreeMap<String, Blob>>,
    versions: u32,
    troubles: VecDeque<(Method, Trouble)>,
}

#[derive(Clone)]
pub struct Service {
    pub transport: FakeTransport,
    state: Arc<Mutex<State>>,
}

impl Service {
    /// An account without a container.
    pub fn new() -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let own = Arc::clone(&state);
        let rule = move |request: &TransportRequest| own.lock().unwrap().answer(request);
        Self {
            transport: FakeTransport::new().otherwise(HttpReply::decide(rule)),
            state,
        }
    }

    /// A new store, as another process has it.
    pub fn store(&self) -> BlobSessionStore {
        BlobSessionStore::over(self.transport.clone(), "sessions").unwrap()
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn trouble(&self, method: Method, trouble: Trouble) {
        self.state().troubles.push_back((method, trouble));
    }

    /// The names of the blobs in all containers.
    pub fn names(&self) -> Vec<String> {
        let state = self.state();
        let blobs = state.containers.values().flat_map(BTreeMap::keys);
        blobs.cloned().collect()
    }

    /// How many requests had this method.
    pub fn count(&self, method: &str) -> usize {
        let paths = self.transport.paths();
        paths.iter().filter(|path| path.starts_with(method)).count()
    }
}

impl State {
    fn answer(&mut self, request: &TransportRequest) -> HttpReply {
        let trouble = self.troubles.front();
        let is_next = trouble.is_some_and(|(method, _)| *method == request.method);
        match self.troubles.pop_front_if(|_| is_next) {
            None => self.work(request),
            Some((_, Trouble::Before(reply))) => reply,
            Some((_, Trouble::After(reply))) => {
                self.work(request);
                reply
            }
        }
    }

    fn work(&mut self, request: &TransportRequest) -> HttpReply {
        if let Some(container) = request.path.strip_suffix("?restype=container") {
            assert_eq!(request.method, Method::PUT);
            if self.containers.contains_key(container) {
                return refused(409, "ContainerAlreadyExists");
            }
            self.containers
                .insert(container.to_owned(), BTreeMap::new());
            return done(201, HeaderMap::new(), "");
        }
        let (container, name) = request.path.split_once('/').unwrap();
        let Some(blobs) = self.containers.get_mut(container) else {
            return refused(404, "ContainerNotFound");
        };
        let old = blobs.get(name);
        if request.method == Method::PUT {
            let header = |name: &str| {
                let value = request.headers.get(name);
                value.map(|value| value.to_str().unwrap().to_owned())
            };
            if header("if-none-match").is_some() && old.is_some() {
                return refused(409, "BlobAlreadyExists");
            }
            if let Some(tag) = header("if-match")
                && old.is_none_or(|old| old.tag != tag)
            {
                return refused(412, "ConditionNotMet");
            }
            self.versions += 1;
            let blob = Blob {
                body: String::from_utf8(request.body.to_vec()).unwrap(),
                tag: format!("\"0x{}\"", self.versions),
                save_id: header("x-ms-meta-save").unwrap(),
                content_type: header("content-type").unwrap(),
            };
            let headers = headers_of(&blob);
            blobs.insert(name.to_owned(), blob);
            return done(201, headers, "");
        }
        let Some(old) = old else {
            return refused(404, "BlobNotFound");
        };
        let wanted = request.headers.get("if-match");
        if wanted.is_some_and(|tag| tag.as_bytes() != old.tag.as_bytes()) {
            return refused(412, "ConditionNotMet");
        }
        let headers = headers_of(old);
        match request.method {
            Method::GET => done(200, headers, &old.body),
            Method::HEAD => done(200, headers, ""),
            _ => {
                blobs.remove(name);
                done(202, HeaderMap::new(), "")
            }
        }
    }
}

fn headers_of(blob: &Blob) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("etag", HeaderValue::from_str(&blob.tag).unwrap());
    let save_id = HeaderValue::from_str(&blob.save_id).unwrap();
    headers.insert("x-ms-meta-save", save_id);
    headers
}

fn done(status: u16, headers: HeaderMap, body: &str) -> HttpReply {
    HttpReply::Answer(StatusCode::from_u16(status).unwrap(), headers, body.into())
}

/// An answer that says no.
pub fn refused(status: u16, code: &'static str) -> HttpReply {
    let status = StatusCode::from_u16(status).unwrap();
    HttpReply::status(status, "<Error/>").with_header("x-ms-error-code", code)
}

/// The key of a session with these owners.
pub fn key(id: &str, owners: &[(&str, &str)]) -> SessionKey {
    let key = SessionKey::new(id).unwrap();
    let with = |key: SessionKey, (name, value): &(&str, &str)| key.with(*name, *value).unwrap();
    owners.iter().fold(key, with)
}

/// A session with one text.
pub fn session(text: &str) -> Session {
    let session = Session::new();
    write(&session, text);
    session
}

pub fn write(session: &Session, text: &str) {
    session.set("text", text.to_owned());
}

pub fn text(session: &Session) -> String {
    session.get("text").unwrap().unwrap()
}
