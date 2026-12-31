//! One request to the service, and what comes back.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_transport::{Transport, TransportRequest};
use http::header::{ACCEPT, CONTENT_TYPE, USER_AGENT};
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use serde_json::Value;

use super::session::newer;
use crate::{CosmosError, CosmosErrorKind};

/// Hierarchical partition keys and vector search need this version or a newer one.
const API_VERSION: &str = "2020-07-15";
/// The service sends at most 4 MB in one page. More is not an answer of the service.
const LONGEST_ANSWER: usize = 32 * 1024 * 1024;

/// The connection that all containers of one client share.
pub(super) struct Connection {
    pub(super) transport: Box<dyn Transport>,
    pub(super) user_agent: HeaderValue,
    pub(super) time_limit: Duration,
    is_closed: AtomicBool,
    /// For each container, by its path: the newest session token of each part.
    tokens: Mutex<HashMap<String, BTreeMap<String, String>>>,
}

/// An answer with a good status.
pub(super) struct Reply {
    pub(super) headers: HeaderMap,
    pub(super) body: Value,
}

impl Reply {
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        text_of(&self.headers, name)
    }
}

impl Connection {
    pub(super) fn new(transport: Box<dyn Transport>, user_agent: HeaderValue) -> Self {
        Self {
            transport,
            user_agent,
            time_limit: Duration::from_secs(60),
            is_closed: AtomicBool::new(false),
            tokens: Mutex::default(),
        }
    }

    pub(super) fn close(&self) {
        self.is_closed.store(true, Ordering::Release);
    }

    /// Sends a request one time. Each status from 300 is an error.
    pub(super) async fn send(
        &self,
        method: Method,
        path: String,
        headers: HeaderMap,
        body: Vec<u8>,
    ) -> Result<Reply, CosmosError> {
        if self.is_closed.load(Ordering::Acquire) {
            let text = "The client for Azure Cosmos DB is closed.";
            return Err(CosmosError::new(CosmosErrorKind::Other, text));
        }
        let mut request = TransportRequest::new(method, path, body);
        let json = HeaderValue::from_static("application/json");
        let version = HeaderValue::from_static(API_VERSION);
        request.headers.insert(ACCEPT, json.clone());
        request.headers.insert(CONTENT_TYPE, json);
        request.headers.insert("x-ms-version", version);
        request.headers.insert(USER_AGENT, self.user_agent.clone());
        request.headers.extend(headers);
        let answer = async {
            let answer = self.transport.send(request).await?;
            let (status, headers) = (answer.status, answer.headers);
            Ok((status, headers, answer.body.read(LONGEST_ANSWER).await?))
        };
        let answer = tokio::time::timeout(self.time_limit, answer).await;
        let (status, headers, body) = answer
            .map_err(|_| {
                let text = "Azure Cosmos DB did not answer in time.";
                CosmosError::new(CosmosErrorKind::Unclear, text)
            })?
            .map_err(CosmosError::of_transport)?;
        if !status.is_success() {
            return Err(refusal(status, &headers, &body));
        }
        let body = if body.is_empty() {
            Value::Null
        } else {
            // The service did the work, but nobody knows what it said.
            serde_json::from_slice(&body).map_err(|error| {
                let text = "The answer of Azure Cosmos DB is not JSON.";
                CosmosError::new(CosmosErrorKind::Unclear, text).with_source(error)
            })?
        };
        Ok(Reply { headers, body })
    }

    fn tokens(&self) -> MutexGuard<'_, HashMap<String, BTreeMap<String, String>>> {
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps the session tokens of an answer, so that a later read sees this write.
    pub(super) fn keep_tokens(&self, container: &str, reply: &Reply) {
        let Some(tokens) = reply.header("x-ms-session-token") else {
            return;
        };
        let mut all = self.tokens();
        let known = all.entry(container.to_owned()).or_default();
        for (part, token) in tokens.split(',').filter_map(|token| token.split_once(':')) {
            match known.get_mut(part) {
                Some(old) if !newer(token, old) => {}
                Some(old) => token.clone_into(old),
                None => {
                    known.insert(part.to_owned(), token.to_owned());
                }
            }
        }
    }

    /// Forgets the tokens of a container that is gone. The service cannot fulfil them for a new one with the same name.
    pub(super) fn forget_tokens(&self, container: &str) {
        self.tokens().remove(container);
    }

    /// The session tokens for a request to one part, or to a part that only the service knows.
    pub(super) fn tokens_for(&self, container: &str, part: Option<&str>) -> Option<HeaderValue> {
        let all = self.tokens();
        let known = all.get(container)?;
        let tokens: Vec<_> = known
            .iter()
            .filter(|(id, _)| part.is_none_or(|part| part == *id))
            .map(|(id, token)| format!("{id}:{token}"))
            .collect();
        let text = Some(tokens.join(",")).filter(|text| !text.is_empty())?;
        HeaderValue::from_str(&text).ok()
    }
}

fn text_of<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

fn refusal(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> CosmosError {
    let sub_status = text_of(headers, "x-ms-substatus").and_then(|text| text.parse().ok());
    let wait = text_of(headers, "x-ms-retry-after-ms").and_then(|text| text.parse().ok());
    let body: Option<Value> = serde_json::from_slice(body).ok();
    let message = body.as_ref().and_then(|body| body.get("message")?.as_str());
    CosmosError::of_status(status.as_u16(), sub_status.filter(|sub| *sub != 0))
        .with_retry_after(wait.map(Duration::from_millis))
        .with_service_message(message.map(Into::into))
}
