//! Stop and start of a process whose memory the service keeps.
//!
//! The service can prepare one process, keep it, and start copies of it for the sessions of users. Each copy learns after its start
//! which session it serves.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::Result;
use agent_framework_hosting::web::{WebLimits, json, read_body};
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::post;
use http::{HeaderMap, StatusCode, header};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::{ErrorSource, error_response};
use crate::LiveConfig;
use crate::config::{SESSION_GUID, SESSION_ID, check_guid};

/// What the service says to a process that it started from a kept memory.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RestoredSession {
    /// The session of this process.
    pub session_id: String,
    /// The id of this start.
    pub restore_id: String,
    /// Variables with other values than at the first start. Read them with [`LiveConfig::variable`].
    pub variables: BTreeMap<String, String>,
}

/// The variables can have secrets.
impl std::fmt::Debug for RestoredSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<_> = self.variables.keys().collect();
        f.debug_struct("RestoredSession")
            .field("session_id", &self.session_id)
            .field("restore_id", &self.restore_id)
            .field("variables", &names)
            .finish()
    }
}

type Before = dyn Fn() -> BoxFuture<'static, Result<()>> + Send + Sync;
type After = dyn Fn(RestoredSession) -> BoxFuture<'static, Result<()>> + Send + Sync;

/// The functions of the program.
#[derive(Clone, Default)]
pub(super) struct Hooks {
    pub(super) before: Option<Arc<Before>>,
    pub(super) after: Option<Arc<After>>,
}

struct Lifecycle {
    config: LiveConfig,
    hooks: Hooks,
    state: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    is_ready: bool,
    session_id: Option<String>,
    restored: BTreeSet<String>,
}

/// The routes. Only the service can reach them, and it does not pass them on to callers.
pub(super) fn routes(config: LiveConfig, hooks: Hooks) -> Router {
    let state = Arc::new(Lifecycle {
        config,
        hooks,
        state: Mutex::default(),
    });
    Router::new()
        .route("/_agent/before-snapshot", post(before))
        .route("/_agent/after-restore", post(after))
        .route("/_before_snapshot", post(before))
        .route("/_after_restore", post(after))
        .with_state(state)
}

fn done() -> Response {
    json(StatusCode::OK, &json!({"status": "ok"}))
}

fn failed(code: &str, message: &str) -> Response {
    let status = StatusCode::INTERNAL_SERVER_ERROR;
    error_response(status, code, message, ErrorSource::User)
}

async fn before(State(life): State<Arc<Lifecycle>>, request: Request) -> Response {
    if read_object(request).await.is_none() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_before_snapshot_request",
            "The before-snapshot request is invalid.",
            ErrorSource::Platform,
        );
    }
    let mut state = life.state.lock().await;
    if !state.is_ready
        && let Some(hook) = &life.hooks.before
        && let Err(error) = hook().await
    {
        tracing::error!(error = %log_text(&error), "the before-snapshot function of the program failed");
        return failed("before_snapshot_failed", "The before-snapshot hook failed.");
    }
    state.is_ready = true;
    done()
}

async fn after(State(life): State<Arc<Lifecycle>>, request: Request) -> Response {
    let restored = read_object(request).await.and_then(read_session);
    let is_hosted = life.config.now().is_hosted;
    let has_guid = |restored: &RestoredSession| {
        let guid = restored.variables.get(SESSION_GUID);
        guid.is_none_or(|guid| check_guid(guid, is_hosted).is_ok())
    };
    let Some(restored) = restored.filter(has_guid) else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_after_restore_request",
            "The after-restore request is invalid.",
            ErrorSource::Platform,
        );
    };
    let mut state = life.state.lock().await;
    let assigned = state.session_id.as_ref();
    if assigned.is_some_and(|assigned| *assigned != restored.session_id) {
        return error_response(
            StatusCode::CONFLICT,
            "session_mismatch",
            "The restored process is already assigned to another session.",
            ErrorSource::Platform,
        );
    }
    // Also after a failure below the process belongs to this session alone.
    state.session_id = Some(restored.session_id.clone());
    if state.restored.contains(&restored.restore_id) {
        return done();
    }
    if let Err(error) = life.restore(&restored).await {
        tracing::error!(error = %log_text(&error), "the after-restore function of the program failed");
        return failed("after_restore_failed", "The after-restore hook failed.");
    }
    state.restored.insert(restored.restore_id);
    state.is_ready = false;
    done()
}

/// Puts the old settings back when it is dropped before its work is done.
struct Undo<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for Undo<F> {
    fn drop(&mut self) {
        if let Some(undo) = self.0.take() {
            undo();
        }
    }
}

impl Lifecycle {
    async fn restore(&self, restored: &RestoredSession) -> Result<()> {
        let undo = self
            .config
            .restore(&restored.session_id, &restored.variables)?;
        let mut undo = Undo(Some(undo));
        if let Some(hook) = &self.hooks.after {
            hook(restored.clone()).await?;
        }
        undo.0 = None;
        Ok(())
    }
}

async fn read_object(request: Request<Body>) -> Option<Value> {
    let (parts, body) = request.into_parts();
    if !is_json(&parts.headers) {
        return None;
    }
    let bytes = read_body(&parts, body, &WebLimits::default()).await.ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value.is_object().then_some(value)
}

fn is_json(headers: &HeaderMap) -> bool {
    let kind = headers.get(header::CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    kind.eq_ignore_ascii_case("application/json")
}

fn read_session(body: Value) -> Option<RestoredSession> {
    #[derive(Deserialize)]
    struct Body {
        session_context: Session,
    }
    #[derive(Deserialize)]
    struct Session {
        session_id: String,
        restore_id: String,
        #[serde(default)]
        session_env_overrides: BTreeMap<String, String>,
    }
    let session = serde_json::from_value::<Body>(body).ok()?.session_context;
    let variables = session.session_env_overrides;
    let is_variable = |(name, value): (&String, &String)| {
        !name.is_empty() && !name.contains(['=', '\0']) && !value.contains('\0')
    };
    let named = variables.get(SESSION_ID);
    let is_valid = !session.session_id.is_empty()
        && !session.session_id.contains('\0')
        && !session.restore_id.is_empty()
        && variables.iter().all(is_variable)
        && named.is_none_or(|named| *named == session.session_id);
    is_valid.then_some(RestoredSession {
        session_id: session.session_id,
        restore_id: session.restore_id,
        variables,
    })
}
