//! A project that keeps files and vector stores.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent_framework_foundry::FoundryProject;
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, Method, StatusCode};
use serde_json::{Value, json};
use tempfile::TempDir;

/// A method, a part of the project, and the number of the request from 1. The number 0 is each one.
type Place = (Method, &'static str, usize);

/// It gives the files the ids `file_1`, `file_2` and so on, and makes the store `vs_abc`.
#[derive(Clone, Default)]
pub struct Shelf {
    seen: Arc<Mutex<Vec<TransportRequest>>>,
    refused: Arc<Mutex<Vec<Place>>>,
    hanging: Arc<Mutex<Option<Place>>>,
    states: Arc<Mutex<VecDeque<Value>>>,
}

impl Shelf {
    /// The store has these statuses: the first one when it is made, and the last one again and again.
    pub fn with_states(states: &[&str]) -> Self {
        let states = states.iter().map(|status| store(status));
        Self {
            states: Arc::new(Mutex::new(states.collect())),
            ..Self::default()
        }
    }

    /// Refuses a request.
    pub fn refuse(self, method: Method, part: &'static str, number: usize) -> Self {
        self.refused.lock().unwrap().push((method, part, number));
        self
    }

    /// Never answers a request.
    pub fn hang(self, method: Method, part: &'static str, number: usize) -> Self {
        *self.hanging.lock().unwrap() = Some((method, part, number));
        self
    }

    pub fn project(&self) -> FoundryProject {
        FoundryProject::from_transport(self.clone())
    }

    pub fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    /// The method and the path of each request, for example `DELETE files/file_1`.
    pub fn lines(&self) -> Vec<String> {
        let requests = self.requests();
        let lines = requests.iter().map(|it| {
            let path = it.path.strip_prefix("openai/v1/").unwrap();
            format!("{} {path}", it.method)
        });
        lines.collect()
    }

    /// The body of the request that made the store.
    pub fn made(&self) -> Value {
        let requests = self.requests();
        let made = requests
            .iter()
            .find(|it| it.method == Method::POST && it.path.ends_with("vector_stores"));
        serde_json::from_slice(&made.unwrap().body).unwrap()
    }

    fn answer(&self, request: &TransportRequest) -> (StatusCode, Value) {
        let part = request.path.split('/').nth(2).unwrap().to_owned();
        let id = request.path.split('/').nth(3).map(str::to_owned);
        let count = self.count(&request.method, &part);
        let refused = self.refused.lock().unwrap().clone();
        if refused.iter().any(|place| self.is_at(place, request)) {
            let text = format!("refused {} {part} {count}", request.method);
            let error = json!({"error": {"code": "BadRequest", "message": text}});
            return (StatusCode::BAD_REQUEST, error);
        }
        let answer = match (&request.method, part.as_str()) {
            (&Method::DELETE, _) => json!({"id": id, "deleted": true}),
            (_, "files") => file(&format!("file_{count}")),
            _ => self.state(),
        };
        (StatusCode::OK, answer)
    }

    fn is_at(&self, (method, part, number): &Place, request: &TransportRequest) -> bool {
        let is_part = request.path.split('/').nth(2) == Some(*part);
        let is_number = *number == 0 || *number == self.count(method, part);
        *method == request.method && is_part && is_number
    }

    fn count(&self, method: &Method, part: &str) -> usize {
        let seen = self.seen.lock().unwrap();
        let same = seen.iter().filter(|it| {
            it.method == method && it.path.split('/').nth(2).is_some_and(|it| it == part)
        });
        same.count()
    }

    fn state(&self) -> Value {
        let mut states = self.states.lock().unwrap();
        if states.len() > 1 {
            return states.pop_front().unwrap();
        }
        states
            .front()
            .cloned()
            .unwrap_or_else(|| store("completed"))
    }
}

impl Transport for Shelf {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.seen.lock().unwrap().push(request.clone());
        let hanging = self.hanging.lock().unwrap().clone();
        if hanging.is_some_and(|place| self.is_at(&place, &request)) {
            return Box::pin(std::future::pending());
        }
        let (status, answer) = self.answer(&request);
        let body = Body::full(answer.to_string());
        let answer = TransportResponse::new(status, HeaderMap::new(), body);
        Box::pin(async { Ok(answer) })
    }
}

fn file(id: &str) -> Value {
    json!({
        "id": id,
        "object": "file",
        "bytes": 11,
        "created_at": 1_700_000_000,
        "filename": "x.txt",
        "purpose": "assistants",
        "status": "processed",
    })
}

pub fn store(status: &str) -> Value {
    let counts = json!({"in_progress": 0, "completed": 0, "failed": 0, "cancelled": 0, "total": 0});
    json!({
        "id": "vs_abc",
        "object": "vector_store",
        "created_at": 1_700_000_000,
        "name": "x",
        "usage_bytes": 0,
        "file_counts": counts,
        "status": status,
        "last_active_at": 1_700_000_000,
    })
}

/// Files with these texts. They go away with the folder.
pub fn files(texts: &[&str]) -> (TempDir, Vec<PathBuf>) {
    let folder = tempfile::tempdir().unwrap();
    let paths = texts.iter().map(|text| {
        let path = folder.path().join(format!("{text}.txt"));
        std::fs::write(&path, text).unwrap();
        path
    });
    let paths = paths.collect();
    (folder, paths)
}

pub const NO_FILES: [&str; 0] = [];
