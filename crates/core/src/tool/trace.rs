//! The span, the measurement and the log lines of one run of a tool.

use std::time::Instant;

use agent_framework_types::{Content, JsonMap};
use serde_json::Value;
use tracing::field::Empty;
use tracing::{Span, debug, error, info};

use super::output::visible_json;
use super::{ToolContext, ToolError, ToolSpec};
use crate::telemetry::metrics::TOOL_DURATION;
use crate::telemetry::{Amount, MetricAttributes, Origin, Telemetry, error_name, names};

/// The names of the values in the properties of a tool that belongs to a server.
const SERVER_NAME: &str = "_mcp_server_name";
const SERVER_URL: &str = "_mcp_server_url";

/// The text in the place of an error that can repeat a hidden argument.
const HIDDEN_ERROR: &str = "The arguments are hidden, so the text of the error is not shown.";

/// Tells about one run of a tool. When it is dropped, the span ends and the time is measured.
pub(super) struct Trace {
    span: Span,
    telemetry: Telemetry,
    name: String,
    start: Instant,
    /// The short name of the error.
    error: Option<String>,
    /// Only the tool may read its arguments.
    has_hidden_arguments: bool,
}

impl Trace {
    /// Starts the span. `None` when the telemetry is off. `shown` stands for arguments that nobody may read.
    pub(super) fn start(
        spec: &ToolSpec,
        arguments: &JsonMap,
        shown: Option<&JsonMap>,
        context: &ToolContext,
    ) -> Option<Self> {
        let telemetry = Telemetry::of(&context.values);
        if !telemetry.is_on() {
            return None;
        }
        let name = spec.name.as_str();
        let call_id = context.call_id.as_str();
        // Safe in a span: `else` is the id of the call.
        let span = tracing::info_span!(
            "execute_tool",
            otel.name = format_args!("execute_tool {name}"),
            otel.kind = "internal",
            otel.status_code = Empty,
            otel.status_description = Empty,
            gen_ai.operation.name = names::operation::EXECUTE_TOOL,
            gen_ai.tool.name = name,
            gen_ai.tool.type = "function",
            gen_ai.tool.call.id = if call_id.is_empty() { "unknown" } else { call_id },
            gen_ai.tool.description = Empty,
            gen_ai.tool.call.arguments = Empty,
            gen_ai.tool.call.result = Empty,
            agent_framework.function.invocation.duration = Empty,
            microsoft.tool.server.name = Empty,
            url.full = Empty,
            server.address = Empty,
            server.port = Empty,
            error.type = Empty,
        );
        describe(&span, spec);
        let has_hidden_arguments = shown.is_some();
        let shown = telemetry
            .is_sensitive()
            .then(|| Value::Object(shown.unwrap_or(arguments).clone()).to_string());
        span.in_scope(|| {
            info!("Function name: {name}");
            if let Some(arguments) = &shown {
                // Safe in a log: `arguments` is here only when the switch for private data is on.
                debug!("Function arguments: {arguments}");
            }
        });
        if let Some(arguments) = shown
            && telemetry.shows_content()
        {
            // Safe in a span: `arguments` is here only when the switch for private data is on.
            span.record(names::TOOL_ARGUMENTS, arguments);
        }
        Some(Self {
            span,
            telemetry: telemetry.clone(),
            name: name.to_owned(),
            start: Instant::now(),
            error: None,
            has_hidden_arguments,
        })
    }

    pub(super) fn span(&self) -> &Span {
        &self.span
    }

    /// Writes down how the tool ended. `show` gives the result as a text. It runs only when somebody may see it.
    pub(super) fn end<T>(mut self, output: &Result<T, ToolError>, show: impl FnOnce(&T) -> String) {
        let name = self.name.as_str();
        match output {
            Ok(result) => {
                let text = self.telemetry.is_sensitive().then(|| show(result));
                self.span.in_scope(|| {
                    info!("Function {name} succeeded.");
                    if let Some(text) = &text {
                        // Safe in a log: `text` is here only when the switch for private data is on.
                        debug!("Function result: {text}");
                    }
                });
                if let Some(text) = text
                    && self.telemetry.shows_content()
                {
                    // Safe in a span: `text` is here only when the switch for private data is on.
                    self.span.record(names::TOOL_RESULT, text);
                }
            }
            Err(end) => {
                let Some((kind, mut text)) = failure(end) else {
                    return;
                };
                if self.has_hidden_arguments {
                    HIDDEN_ERROR.clone_into(&mut text);
                }
                self.telemetry.fail(&self.span, &kind, &text);
                self.span.in_scope(|| {
                    if self.telemetry.is_sensitive() {
                        // Safe in a log: `text` is here only when the switch for private data is on.
                        error!("Function failed. Error: {text}");
                    } else {
                        error!("Function failed: {name} ({kind}).");
                    }
                });
                self.error = Some(kind);
            }
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        let seconds = self.start.elapsed().as_secs_f64();
        self.span.record(names::FUNCTION_DURATION, seconds);
        let mut attributes: MetricAttributes = vec![
            (names::OPERATION, names::operation::EXECUTE_TOOL.into()),
            (names::TOOL_NAME, self.name.as_str().into()),
            (names::TOOL_TYPE, "function".into()),
            (names::FUNCTION_NAME, self.name.as_str().into()),
        ];
        if let Some(error) = self.error.take() {
            attributes.push((names::ERROR_TYPE, error.into()));
        }
        let sink = self.telemetry.sink();
        self.span
            .in_scope(|| sink.measure(&TOOL_DURATION, Amount::Seconds(seconds), &attributes));
    }
}

/// The facts that not each tool has.
fn describe(span: &Span, spec: &ToolSpec) {
    if !spec.description.is_empty() {
        // Safe in a span: `description` is a text of the program for the model.
        span.record(names::TOOL_DESCRIPTION, spec.description.as_str());
    }
    let property = |name| {
        let value = spec.additional_properties.get(name)?;
        value.as_str().filter(|text| !text.is_empty())
    };
    if let Some(server) = property(SERVER_NAME) {
        span.record(names::TOOL_SERVER_NAME, server);
    }
    if let Some(origin) = property(SERVER_URL).and_then(Origin::of) {
        // Safe in a span: `url` has no user, no password and no path.
        span.record(names::URL_FULL, origin.url);
        span.record(names::SERVER_ADDRESS, origin.host);
        // `OpenTelemetry` has only numbers with a sign. Another one becomes a text.
        span.record(names::SERVER_PORT, i64::from(origin.port));
    }
}

/// The short name and the text of a failure. A question for a person and an early end of the run are no failures.
fn failure(end: &ToolError) -> Option<(String, String)> {
    match end {
        ToolError::Failed(error) | ToolError::Abort(error) => {
            Some((error_name(error), error.to_string()))
        }
        ToolError::InvalidArguments(error) => {
            Some(("InvalidArguments".to_owned(), error.detail.clone()))
        }
        ToolError::Refused(text) => Some(("Tool".to_owned(), text.clone())),
        ToolError::NeedsInput(_) | ToolError::EndRun(_) => None,
    }
}

/// The texts of a result, one per line. A result without a text is JSON.
pub(super) fn contents_text(contents: &[Content]) -> String {
    let texts: Vec<&str> = contents.iter().filter_map(Content::as_text).collect();
    if texts.is_empty() {
        return Value::from_iter(contents.iter().map(visible_json)).to_string();
    }
    texts.join("\n")
}

/// A plain value as a text.
pub(super) fn value_text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}
