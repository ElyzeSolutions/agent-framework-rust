//! Spans around the requests to a server.

use agent_framework_core::telemetry::{LogPrivate, LogText, Telemetry, log_private, log_text};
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
        // Safe in a span: `method` is a word of the protocol.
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
                // `OpenTelemetry` has only numbers with a sign. Another one becomes a text.
                span.record("server.port", i64::from(*port));
            }
            Target::Process { .. } => {
                span.record("network.transport", "pipe");
            }
            Target::Other => {}
        }
        span
    }

    /// Marks a span as failed. The text goes in only when the program allows it.
    pub(crate) fn fail(&self, telemetry: &Telemetry, span: &Span, kind: &str, text: &str) {
        span.record("error.type", kind);
        span.record("otel.status_code", "ERROR");
        if self.shows_text || telemetry.is_sensitive() {
            // Safe in a span: `text` is here only when the switch for private data is on.
            span.record("otel.status_description", text);
            // The layer for `OpenTelemetry` makes the event `exception` of it.
            span.in_scope(
                // Safe in a log: `text` is here only when the program allows private data.
                || tracing::error!(exception.type = kind, exception.message = text, "exception"),
            );
        }
    }

    /// Marks a span as failed with an error of this crate.
    pub(crate) fn fail_with(&self, telemetry: &Telemetry, span: &Span, error: &Error) {
        let kind = error
            .downcast_ref::<McpError>()
            .map_or("tool_error", McpError::name);
        self.fail(telemetry, span, kind, error.message());
    }

    /// The program allows private data for this server, or for the whole process. A log line of a connection belongs to no run.
    fn shows_private_data(&self) -> bool {
        self.shows_text || Telemetry::process().is_sensitive()
    }

    /// What a log line says about an error.
    pub(crate) fn log_text<'a>(&self, error: &'a Error) -> LogText<'a> {
        log_text(error).shown_when(self.shows_private_data())
    }

    /// A text of the server for a log line.
    pub(crate) fn log_private<'a>(&self, text: &'a str) -> LogPrivate<'a, str> {
        log_private(text).shown_when(self.shows_private_data())
    }
}
