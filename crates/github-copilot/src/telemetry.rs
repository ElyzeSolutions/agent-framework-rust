//! The `OpenTelemetry` settings of the program.

use std::collections::BTreeMap;
use std::ffi::OsString;

use agent_framework_core::types::JsonMap;
use copilot_sdk::{OtelExporterType, OtlpHttpProtocol, TelemetryConfig};
use serde_json::Value;

/// Reads the setting. A wrong value is no reason to stop: then the program sends nothing.
pub(crate) fn parse(text: &str) -> Option<TelemetryConfig> {
    match serde_json::from_str(text) {
        Ok(Value::Object(fields)) => Some(read(&fields)).filter(|config| !config.is_empty()),
        Ok(_) => {
            tracing::warn!(
                "Ignoring invalid GITHUB_COPILOT_TELEMETRY value; expected a JSON object with TelemetryConfig keys."
            );
            None
        }
        Err(_) => {
            tracing::warn!(
                "Ignoring malformed GITHUB_COPILOT_TELEMETRY value; expected a JSON object with TelemetryConfig keys."
            );
            None
        }
    }
}

fn read(fields: &JsonMap) -> TelemetryConfig {
    let text = |name| fields.get(name).and_then(Value::as_str);
    let mut config = TelemetryConfig::default();
    config.otlp_endpoint = text("otlp_endpoint").map(str::to_owned);
    config.otlp_protocol = text("otlp_protocol").and_then(|name| match name {
        "http/json" => Some(OtlpHttpProtocol::HttpJson),
        "http/protobuf" => Some(OtlpHttpProtocol::HttpProtobuf),
        _ => None,
    });
    config.file_path = text("file_path").map(Into::into);
    config.exporter_type = text("exporter_type").and_then(|name| match name {
        "otlp-http" => Some(OtelExporterType::OtlpHttp),
        "file" => Some(OtelExporterType::File),
        _ => None,
    });
    config.source_name = text("source_name").map(str::to_owned);
    config.capture_content = fields.get("capture_content").and_then(Value::as_bool);
    config
}

/// The program reads its settings from these variables.
pub(crate) fn put_into(config: &TelemetryConfig, all: &mut BTreeMap<String, OsString>) {
    let mut set = |name: &str, value: Option<OsString>| {
        all.extend(value.map(|value| (name.to_owned(), value)));
    };
    set("COPILOT_OTEL_ENABLED", Some("true".into()));
    let endpoint = config.otlp_endpoint.as_ref();
    set("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint.map(Into::into));
    let protocol = config.otlp_protocol.map(OtlpHttpProtocol::as_str);
    set("OTEL_EXPORTER_OTLP_PROTOCOL", protocol.map(Into::into));
    let file = config.file_path.as_ref();
    set("COPILOT_OTEL_FILE_EXPORTER_PATH", file.map(Into::into));
    let exporter = config.exporter_type.map(OtelExporterType::as_str);
    set("COPILOT_OTEL_EXPORTER_TYPE", exporter.map(Into::into));
    let source = config.source_name.as_ref();
    set("COPILOT_OTEL_SOURCE_NAME", source.map(Into::into));
    if let Some(capture) = config.capture_content {
        let kind = if capture { "SPAN_ONLY" } else { "NO_CONTENT" };
        set(
            "OTEL_INSTRUMENTATION_GENAI_CAPTURE_CONTENT",
            Some(kind.into()),
        );
        let old = "OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT";
        set(old, Some(capture.to_string().into()));
    }
}
