//! The names of the headers between the service and a container.

/// Request: the user. The service writes it, and it removes the one of a caller.
pub const USER_ID: &str = "x-agent-user-id";
/// Request: the id of the call, for requests to other services of the project.
pub const CALL_ID: &str = "x-agent-foundry-call-id";
/// Request: the start of the names that a caller can use for own headers.
pub const CLIENT_PREFIX: &str = "x-client-";
/// Answer: the session of the request.
pub const SESSION_ID: &str = "x-agent-session-id";
/// Both ways: the id of the request in the logs.
pub const REQUEST_ID: &str = "x-request-id";
/// Answer: the software of the server.
pub const SERVER: &str = "x-platform-server";
/// Answer with an error: who has to act, `user`, `platform` or `upstream`.
pub const ERROR_SOURCE: &str = "x-platform-error-source";
/// Request: the trace of the caller.
pub(crate) const TRACE: &str = "traceparent";
/// Request: the id of the request in the logs of a client of Azure.
pub(crate) const CLIENT_REQUEST_ID: &str = "x-ms-client-request-id";
