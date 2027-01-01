//! Says when a failed request may go to another client.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{ChatOptions, ToolRunner};
use agent_framework_transport::{ServiceError, TransportError, TransportErrorKind};
use http::StatusCode;
use serde_json::Value;

/// True when the service can run tools for this request. Such a tool can cost money or change something.
pub(super) fn has_service_tools(options: &ChatOptions) -> bool {
    let mut tools = options.tools.iter();
    let extra = |name| options.extra.get(name).filter(|value| !value.is_null());
    let open = extra("tools").and_then(Value::as_array);
    let is_own = |tool: &Value| {
        let kind = tool.get("type").and_then(Value::as_str);
        kind.is_none_or(|kind| matches!(kind, "function" | "custom"))
    };
    tools.any(|tool| matches!(tool.runner(), ToolRunner::Service(_)))
        || open.is_some_and(|tools| !tools.iter().all(is_own))
        || extra("web_search_options").is_some()
        || extra("mcp_servers").is_some()
}

/// True when this error says that the service did not work on the request.
pub(super) fn did_not_run(error: &Error) -> bool {
    if let Some(cause) = error.downcast_ref::<TransportError>() {
        return matches!(
            cause.kind(),
            TransportErrorKind::Connect
                | TransportErrorKind::Busy
                | TransportErrorKind::Credential
                | TransportErrorKind::Refused
        );
    }
    let cause = error.downcast_ref::<ServiceError>();
    if let Some(status) = cause.and_then(|cause| cause.status) {
        let is_refusal = status.is_client_error() && status != StatusCode::REQUEST_TIMEOUT;
        // The service has too much work, so it did not start with this one.
        return is_refusal || matches!(status.as_u16(), 503 | 529);
    }
    matches!(
        error.kind(),
        ErrorKind::InvalidValue
            | ErrorKind::InvalidType
            | ErrorKind::SettingNotFound
            | ErrorKind::ChatClientInvalidAuth
            | ErrorKind::ChatClientInvalidRequest
    )
}
