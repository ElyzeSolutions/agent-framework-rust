//! Who asks, on the way through the server of the SDK.
//!
//! The SDK gives an executor only the headers of a request, and a store not even them. So the identity goes two ways: as a value of the
//! running request for the stores, and as one more "header" for the executor. The name of that one has spaces, so no request over HTTP
//! can have it.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use agent_framework_a2a::protocol::A2AError;
use agent_framework_a2a::server::ServiceParams;
use agent_framework_core::types::Result;
use agent_framework_foundry_hosting::{CallId, HostConfig, RequestContext, RequestScope};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};

const CARRIED: &str = "agent framework: foundry caller";
/// The header with the version of the protocol, and the only version.
pub(crate) const VERSION: &str = "a2a-version";
pub(crate) const SUPPORTED: &str = "1.0";

tokio::task_local! {
    static REQUEST: Arc<RequestContext>;
}

/// Does the work of a request.
pub(crate) async fn in_request<F: Future>(context: RequestContext, work: F) -> F::Output {
    REQUEST.scope(Arc::new(context), work).await
}

/// The call of the request that runs here. In other work, for example a run in the background, the function finds it.
pub(crate) fn call_of_request(other: impl FnOnce() -> Option<CallId>) -> Option<CallId> {
    let call = REQUEST.try_with(|context| context.call_id.clone());
    call.unwrap_or_else(|_| other())
}

pub(crate) fn sha256(text: &str) -> String {
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        // A `String` takes each text.
        let _ = write!(hash, "{byte:02x}");
    }
    hash
}

/// The owner of tasks and conversations.
#[derive(Clone)]
pub(crate) struct Caller {
    pub(crate) context: RequestContext,
    /// A hash of the user and the tenant. It is the same as in Python.
    pub(crate) owner: String,
    /// The mark in the store of the task that a message continues. The run writes only when nobody else did in between.
    pub(crate) mark: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Carried {
    user: Option<String>,
    call: Option<String>,
    request: String,
    client_headers: BTreeMap<String, String>,
    owner: String,
    mark: Option<String>,
}

impl Caller {
    /// Checks the request that runs here.
    pub(crate) fn of_request(
        config: &HostConfig,
        params: &ServiceParams,
        tenant: Option<&str>,
    ) -> std::result::Result<Self, A2AError> {
        let versions = params.get(VERSION).map_or(&[][..], Vec::as_slice);
        match versions {
            [version] if version == SUPPORTED => {}
            [version] => return Err(A2AError::version_not_supported(version)),
            _ => {
                let text = "Conflicting A2A-Version selectors";
                return Err(A2AError::invalid_params(text));
            }
        }
        let context = REQUEST.try_with(|context| RequestContext::clone(context));
        let context = context.map_err(|_| A2AError::internal(crate::FAILED))?;
        let has_user = context
            .user_id
            .as_ref()
            .is_some_and(|id| !id.trim().is_empty());
        if config.is_hosted && !(has_user && context.call_id.is_some()) {
            let text = "Foundry hosted A2A requests require a trusted user ID and call ID.";
            return Err(A2AError::invalid_request(text));
        }
        // Python also has the name of a user of the A2A server here. It is always empty.
        let identity = json!([context.user_id.as_deref(), tenant.unwrap_or_default(), ""]);
        Ok(Self {
            owner: sha256(&identity.to_string()),
            context,
            mark: None,
        })
    }

    /// Adds the caller to the headers for the executor.
    pub(crate) fn write(&self, params: &ServiceParams) -> ServiceParams {
        let mut params = params.clone();
        let context = &self.context;
        let carried = Carried {
            user: context.user_id.as_deref().map(str::to_owned),
            call: context.call_id.as_ref().map(|id| id.as_str().to_owned()),
            request: context.request_id.to_string(),
            client_headers: context.client_headers.clone(),
            owner: self.owner.clone(),
            mark: self.mark.clone(),
        };
        // Texts always have a JSON form.
        let carried = serde_json::to_string(&carried).unwrap_or_default();
        params.insert(CARRIED.to_owned(), vec![carried]);
        params
    }

    /// Reads what [`write`](Self::write) wrote.
    pub(crate) fn read(params: &ServiceParams) -> Option<Self> {
        let carried = params.get(CARRIED)?.first()?;
        let carried: Carried = serde_json::from_str(carried).ok()?;
        let context = RequestContext {
            user_id: carried.user.map(Into::into),
            call_id: carried.call.map(CallId::new),
            session_id: None,
            request_id: carried.request.into(),
            client_headers: carried.client_headers,
        };
        Some(Self {
            context,
            owner: carried.owner,
            mark: carried.mark,
        })
    }

    /// The name of a conversation. The caller chooses its id, so the name has only the hash.
    pub(crate) fn conversation(&self, context_id: &str) -> String {
        let mut hash = sha256(context_id);
        hash.truncate(32);
        format!("{}/{hash}", self.owner)
    }

    /// The place of the sessions. A conversation belongs to the owner of its tasks, and not to the sandbox that serves one request.
    pub(crate) fn scope(&self, config: &HostConfig) -> Result<Option<RequestScope>> {
        if !config.is_hosted {
            return Ok(None);
        }
        let config = HostConfig {
            session_id: self.owner.clone(),
            ..config.clone()
        };
        RequestScope::new(&config, &self.context, None).map(Some)
    }
}
