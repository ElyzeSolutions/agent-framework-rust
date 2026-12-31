//! Settings and headers of one request.

use agent_framework_foundry_hosting::{CallId, HostConfig, RequestContext, RequestScope};

/// The settings of a sandbox, or of an own machine.
pub(crate) fn config(is_hosted: bool, session_id: &str) -> HostConfig {
    HostConfig {
        is_hosted,
        session_id: session_id.to_owned(),
        ..HostConfig::default()
    }
}

/// What the service says about a request.
pub(crate) fn context(call: Option<&str>, user: Option<&str>, session: &str) -> RequestContext {
    RequestContext {
        user_id: user.map(Into::into),
        call_id: call.map(CallId::new),
        session_id: Some(session).filter(|id| !id.is_empty()).map(Into::into),
        ..RequestContext::default()
    }
}

/// A request of `user-1` in `sandbox-1`.
pub(crate) fn call(id: &str) -> RequestContext {
    context(Some(id), Some("user-1"), "sandbox-1")
}

/// The scope of a request in the service.
pub(crate) fn scope(context: &RequestContext) -> RequestScope {
    let sandbox = context.session_id.as_deref().unwrap_or("sandbox-1");
    RequestScope::new(&config(true, sandbox), context, None).unwrap()
}
