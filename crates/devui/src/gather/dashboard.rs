//! The traces of a server that sends them to an Aspire Dashboard and not to the screen.
//!
//! The dashboard is a program for one developer. It takes the spans of each language with `OTLP`, and it gives them back with its
//! telemetry interface.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_framework_core::Secret;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{HttpTransport, Transport, TransportRequest, TransportResponse};
use http::{HeaderName, HeaderValue, Method, StatusCode, Uri};
use serde_json::Value;
use tokio::sync::Mutex;
use tokio::time::timeout;

use super::spans::events_of;
use crate::access::is_own_computer;
use crate::json::Json as _;

/// The dashboard is on the own computer, so it answers at once or not at all.
const LONGEST: Duration = Duration::from_secs(2);
/// The most bytes of one trace.
const LARGEST: usize = 32 * 1024 * 1024;

/// The way to an Aspire Dashboard on the own computer.
#[derive(Clone)]
pub struct Dashboard {
    transport: Arc<dyn Transport>,
    key: Option<Secret>,
    /// It answered once. A later failure does not hide the traces again.
    has_answered: Arc<AtomicBool>,
    asking: Arc<Mutex<()>>,
}

impl std::fmt::Debug for Dashboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dashboard")
            .field("has_answered", &self.has_answered)
            .finish_non_exhaustive()
    }
}

impl Dashboard {
    /// The dashboard at this address, for example `http://localhost:18888`, with the key of its telemetry interface.
    ///
    /// # Errors
    ///
    /// The address is not one of the own computer. The key must not go to another one.
    pub fn new(address: &str, key: Option<Secret>) -> Result<Self> {
        let host = address.parse::<Uri>().ok();
        let host = host.as_ref().and_then(Uri::host).unwrap_or_default();
        if !is_own_computer(host) {
            let text =
                "The dashboard must be on the own computer, for example http://localhost:18888.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let transport = HttpTransport::new(address).map_err(|error| {
            let text = "The address of the dashboard is not valid.";
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        Ok(Self::with_transport(transport, key))
    }

    /// Uses this way to the dashboard.
    pub fn with_transport(transport: impl Transport + 'static, key: Option<Secret>) -> Self {
        Self {
            transport: Arc::new(transport),
            key: key.filter(|key| !key.is_empty()),
            has_answered: Arc::default(),
            asking: Arc::default(),
        }
    }

    async fn ask(&self, path: String) -> Option<TransportResponse> {
        let mut request = TransportRequest::new(Method::GET, path, "");
        if let Some(key) = &self.key {
            let mut key = HeaderValue::from_str(key.expose()).ok()?;
            key.set_sensitive(true);
            let name = HeaderName::from_static("x-api-key");
            request.headers.insert(name, key);
        }
        self.transport.send(request).await.ok()
    }

    /// True after the dashboard gave a good answer once.
    pub async fn is_available(&self) -> bool {
        let has_answered = || self.has_answered.load(Ordering::Acquire);
        if has_answered() {
            return true;
        }
        // Several pages can ask at the same time.
        let _turn = self.asking.lock().await;
        if has_answered() {
            return true;
        }
        let answer = self.ask("api/telemetry/resources".to_owned());
        let answer = timeout(LONGEST, answer).await.ok().flatten();
        let is_good = answer.is_some_and(|answer| answer.status.is_success());
        if is_good {
            self.has_answered.store(true, Ordering::Release);
        } else {
            tracing::debug!("the dashboard does not answer");
        }
        is_good
    }

    /// The spans of a trace as events for the screen. An empty list means that the dashboard does not have them yet, and nothing means
    /// that it did not answer.
    pub async fn events(
        &self,
        trace_id: &str,
        response_id: &str,
        entity_id: &str,
    ) -> Option<Vec<Value>> {
        let read = async {
            let answer = self.ask(format!("api/telemetry/traces/{trace_id}")).await?;
            if answer.status == StatusCode::NOT_FOUND {
                return Some(Vec::new());
            }
            if !answer.status.is_success() {
                return None;
            }
            let body = answer.body.read(LARGEST).await.ok()?;
            let body: Value = serde_json::from_slice(&body).ok()?;
            let (total, given) = (
                body.at("totalCount").as_i64(),
                body.at("returnedCount").as_i64(),
            );
            // A part of a trace would look like the whole one.
            if total.is_some() && given.is_some() && total != given {
                return None;
            }
            Some(events_of(body.at("data"), response_id, entity_id))
        };
        timeout(LONGEST, read).await.ok().flatten()
    }
}
