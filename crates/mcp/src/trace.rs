//! Spans around the requests to a server.

use agent_framework_core::types::Error;
use tracing::Span;
use tracing::field::Empty;

use crate::McpError;
use crate::link::Target;

/// What the spans of one server have in common.
#[derive(Debug, Clone)]
pub(crate) struct Trace {
    target: Target,
    /// The program allows the text of errors in traces and logs.
    shows_text: bool,
}

/// What a request is about, for the name of its span.
#[derive(Clone, Copy)]
pub(crate) enum Subject<'a> {
    Nothing,
    Tool(&'a str),
    Prompt(&'a str),
}

impl Trace {
    pub(crate) const fn new(target: Target, shows_text: bool) -> Self {
        Self { target, shows_text }
    }

    pub(crate) fn span(&self, method: &'static str, subject: Subject<'_>) -> Span {
        let name = match subject {
            Subject::Nothing => method.to_owned(),
            Subject::Tool(name) | Subject::Prompt(name) => format!("{method} {name}"),
        };
        let span = tracing::info_span!(
            "mcp",
            otel.name = name,
            otel.kind = "client",
            otel.status_code = Empty,
            otel.status_description = Empty,
            mcp.method.name = method,
            mcp.protocol.version = Empty,
            gen_ai.operation.name = Empty,
            gen_ai.tool.name = Empty,
            gen_ai.prompt.name = Empty,
            network.transport = Empty,
            network.protocol.name = Empty,
            server.address = Empty,
            server.port = Empty,
            error.type = Empty,
        );
        match subject {
            Subject::Nothing => {}
            Subject::Tool(name) => {
                span.record("gen_ai.tool.name", name);
                span.record("gen_ai.operation.name", "execute_tool");
            }
            Subject::Prompt(name) => {
                span.record("gen_ai.prompt.name", name);
            }
        }
        match &self.target {
            Target::Http { host, port, .. } => {
                span.record("network.transport", "tcp");
                span.record("network.protocol.name", "http");
                span.record("server.address", host.as_str());
                span.record("server.port", *port);
            }
            Target::Process { .. } => {
                span.record("network.transport", "pipe");
            }
            Target::Other => {}
        }
        span
    }

    /// Marks a span as failed. The text goes in only when the program allows it.
    pub(crate) fn fail(&self, span: &Span, kind: &str, text: &str) {
        span.record("error.type", kind);
        span.record("otel.status_code", "ERROR");
        if self.shows_text {
            span.record("otel.status_description", text);
        }
    }

    /// Marks a span as failed with an error of this crate.
    pub(crate) fn fail_with(&self, span: &Span, error: &Error) {
        let kind = error
            .downcast_ref::<McpError>()
            .map_or("tool_error", McpError::name);
        self.fail(span, kind, error.message());
    }

    /// The text of an error for a log, or only its short name.
    pub(crate) fn log_text(&self, error: &Error) -> String {
        if self.shows_text {
            return error.message().to_owned();
        }
        error
            .downcast_ref::<McpError>()
            .map_or("error", McpError::name)
            .to_owned()
    }
}
