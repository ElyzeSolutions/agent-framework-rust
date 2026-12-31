//! A fake of the service, for the whole way from a store to the bytes of a request.

pub mod logs;
mod query;
mod service;
mod sql;
#[cfg(feature = "vectors")]
pub mod vectors;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use agent_framework_cosmos::{Container, CosmosClient, RestClient};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse,
};
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::{Value, json};

use service::{State, Table};

/// A request as the service got it.
#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Seen {
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .map_or("", |value| value.to_str().unwrap())
    }

    pub fn is_query(&self) -> bool {
        self.header("x-ms-documentdb-isquery") == "True"
    }

    pub fn is_batch(&self) -> bool {
        self.header("x-ms-cosmos-is-batch-request") == "True"
    }

    pub fn partition(&self) -> Value {
        serde_json::from_str(self.header("x-ms-documentdb-partitionkey")).unwrap_or_default()
    }

    /// The operations of a batch with this name: the document of a creation, else the id.
    pub fn operations(&self, name: &str) -> Vec<Value> {
        let all = self.body.as_array().unwrap().iter();
        let same = all.filter(|operation| operation["operationType"] == name);
        same.map(|operation| match name {
            "Create" | "Replace" | "Upsert" => operation["resourceBody"].clone(),
            _ => operation["id"].clone(),
        })
        .collect()
    }

    pub fn query(&self) -> &str {
        self.body["query"].as_str().unwrap()
    }
}

/// What happens instead of a normal answer, one time.
pub enum Trouble {
    /// The service does nothing and answers with this status and these headers.
    Status(u16, Vec<(&'static str, &'static str)>),
    /// The service does nothing and gives this good answer.
    Answer(Value),
    /// The service does nothing, and the connection breaks.
    LostRequest,
    /// The service does the work, and the connection breaks.
    LostAnswer,
    /// The service cannot be reached.
    NoConnection,
    /// The service never answers.
    Silence,
    /// Somebody else is faster: this runs before the request.
    Before(Box<dyn FnOnce(&Fake) + Send>),
    /// Somebody else works directly after the request.
    After(Box<dyn FnOnce(&Fake) + Send>),
}

/// The fake. A copy is the same service.
#[derive(Clone)]
pub struct Fake(Arc<Mutex<State>>);

impl Fake {
    /// An account with one empty database `db1`.
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            databases: vec!["db1".into()],
            tables: BTreeMap::new(),
            seen: Vec::new(),
            troubles: Vec::new(),
            parts: 1,
            page: usize::MAX,
            etag: 0,
            is_strict: true,
            charge: "3.5".into(),
        })))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn client(&self) -> Arc<dyn CosmosClient> {
        Arc::new(RestClient::over(self.clone()))
    }

    /// Another program creates this database.
    pub fn add_database(&self, name: &str) {
        self.lock().databases.push(name.into());
    }

    /// Another program creates a container with this description.
    pub fn add_table(&self, name: &str, spec: Value) {
        self.lock().tables.insert(name.into(), Table::new(spec));
    }

    /// A container that exists already.
    pub fn table(&self, name: &str, key: &[&str]) -> Arc<dyn Container> {
        let spec = json!({ "id": name, "partitionKey": { "paths": key } });
        self.lock().tables.insert(name.into(), Table::new(spec));
        self.client().container("db1", name).unwrap()
    }

    /// The container `history` with the partition key of the Python version.
    pub fn history_table(&self) -> Arc<dyn Container> {
        self.table("history", &["/session_id"])
    }

    pub fn delete_table(&self, name: &str) {
        self.lock().tables.remove(name);
    }

    pub fn tables(&self) -> Vec<String> {
        self.lock().tables.keys().cloned().collect()
    }

    pub fn spec(&self, name: &str) -> Value {
        self.lock().tables[name].spec.clone()
    }

    pub fn databases(&self) -> Vec<String> {
        self.lock().databases.clone()
    }

    /// Splits each container into so many parts.
    pub fn set_parts(&self, parts: usize) {
        self.lock().parts = parts;
    }

    /// The service gives at most so many documents in one answer.
    pub fn set_page(&self, page: usize) {
        self.lock().page = page;
    }

    /// What each query costs, as the service writes it.
    pub fn set_charge(&self, charge: &str) {
        self.lock().charge = charge.into();
    }

    /// Changes the description of a container past the store.
    pub fn change_spec(&self, name: &str, change: impl FnOnce(&mut Value)) {
        change(&mut self.lock().tables.get_mut(name).unwrap().spec);
    }

    /// The service does not look at the condition of a read in a batch.
    pub fn ignore_conditions_of_reads(&self) {
        self.lock().is_strict = false;
    }

    /// The next request that matches meets this trouble.
    pub fn trouble(&self, matches: fn(&Seen) -> bool, trouble: Trouble) {
        self.lock().troubles.push((matches, trouble));
    }

    /// Writes a document past the store, as another program does.
    pub fn put(&self, table: &str, document: Value) {
        let mut state = self.lock();
        let (parts, etag) = (state.parts, state.next_etag());
        let table = state.tables.get_mut(table).unwrap();
        let partition = table.key_of(&document);
        let id = document["id"].clone();
        table
            .documents
            .retain(|known| known.partition != partition || known.document["id"] != id);
        table.add(partition, document, etag, parts);
    }

    /// Removes documents past the store.
    pub fn remove(&self, table: &str, gone: impl Fn(&Value) -> bool) {
        let mut state = self.lock();
        let table = state.tables.get_mut(table).unwrap();
        table.documents.retain(|known| !gone(&known.document));
    }

    /// The documents in the order in which they were written, without the fields of the service.
    pub fn documents(&self, table: &str) -> Vec<Value> {
        let state = self.lock();
        let documents = state.tables[table].documents.iter();
        documents
            .map(|stored| {
                let mut document = stored.document.clone();
                document
                    .as_object_mut()
                    .unwrap()
                    .retain(|key, _| !key.starts_with('_'));
                document
            })
            .collect()
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.lock().seen.clone()
    }

    pub fn forget(&self) {
        self.lock().seen.clear();
    }

    pub fn queries(&self) -> Vec<Seen> {
        self.seen().into_iter().filter(Seen::is_query).collect()
    }

    pub fn batches(&self) -> Vec<Seen> {
        self.seen().into_iter().filter(Seen::is_batch).collect()
    }

    /// The creations of containers.
    pub fn creations(&self) -> Vec<Seen> {
        let is_creation = |seen: &Seen| seen.method == "POST" && seen.path.ends_with("/colls");
        self.seen().into_iter().filter(is_creation).collect()
    }
}

impl Transport for Fake {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let body = if request.body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&request.body).unwrap()
        };
        let seen = Seen {
            method: request.method.to_string(),
            path: request.path,
            headers: request.headers,
            body,
        };
        Box::pin(async move {
            // Another task can work between two requests, as with a real service.
            tokio::task::yield_now().await;
            let trouble = {
                let mut state = self.lock();
                state.seen.push(seen.clone());
                let place = state
                    .troubles
                    .iter()
                    .position(|(matches, _)| matches(&seen));
                place.map(|place| state.troubles.remove(place).1)
            };
            let broken = |kind| Err(TransportError::new(kind, "fake"));
            let (status, headers, body) = match trouble {
                None => self.answer(&seen),
                Some(Trouble::Before(work)) => {
                    work(self);
                    self.answer(&seen)
                }
                Some(Trouble::After(work)) => {
                    let answer = self.answer(&seen);
                    work(self);
                    answer
                }
                Some(Trouble::Status(status, headers)) => {
                    let headers = headers.into_iter().map(|(name, value)| {
                        (
                            http::HeaderName::from_static(name),
                            HeaderValue::from_static(value),
                        )
                    });
                    (status, headers.collect(), json!({ "message": "fake" }))
                }
                Some(Trouble::Answer(body)) => (200, HeaderMap::new(), body),
                Some(Trouble::LostRequest) => return broken(TransportErrorKind::Interrupted),
                Some(Trouble::NoConnection) => return broken(TransportErrorKind::Connect),
                Some(Trouble::Silence) => std::future::pending().await,
                Some(Trouble::LostAnswer) => {
                    self.answer(&seen);
                    return broken(TransportErrorKind::Interrupted);
                }
            };
            Ok(TransportResponse::new(
                StatusCode::from_u16(status).unwrap(),
                headers,
                Body::full(body.to_string()),
            ))
        })
    }
}
