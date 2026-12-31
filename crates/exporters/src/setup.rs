//! The set-up of a program.

use std::time::Duration;

use agent_framework_core::telemetry::{Enable, Telemetry};
use agent_framework_core::types::Result;
use agent_framework_core::{Secret, SettingValue, Settings};
use opentelemetry::KeyValue;
use opentelemetry_sdk::logs::{LogExporter, LoggerProviderBuilder};
use opentelemetry_sdk::metrics::exporter::PushMetricExporter;
use opentelemetry_sdk::metrics::{Instrument, MeterProviderBuilder, PeriodicReader, Stream};
use opentelemetry_sdk::trace::{SpanExporter, TracerProviderBuilder};
use tracing::warn;

use crate::otlp::{Identity, Options};
use crate::plan::vs_code;
use crate::resource::Service;
use crate::{Compression, Exporters, Plan, Protocol};

/// How often measurements go out.
const INTERVAL: Duration = Duration::from_secs(5);

/// Adds something to the builder of a provider.
pub(crate) type Step<B> = Box<dyn FnOnce(B) -> B + Send>;

/// Adds an exporter for measurements.
pub(crate) fn periodic(exporter: impl PushMetricExporter) -> Step<MeterProviderBuilder> {
    let reader = PeriodicReader::builder(exporter);
    let reader = reader.with_interval(INTERVAL).build();
    Box::new(move |builder| builder.with_reader(reader))
}

/// Sets up exporters for spans, measurements and messages.
///
/// A value of the program wins over a variable. The variables are the usual ones of `OpenTelemetry`, for example
/// `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_SERVICE_NAME`, and `ENABLE_CONSOLE_EXPORTERS` and `VS_CODE_EXTENSION_PORT`. They are read in the
/// places that the [`Telemetry`] has its settings from, so a `.env` file counts too.
#[derive(Default)]
#[must_use]
pub struct Setup {
    service: Service,
    otlp: Options,
    switches: Enable,
    console: Option<bool>,
    vs_code_port: Option<u16>,
    pub(crate) spans: Vec<Step<TracerProviderBuilder>>,
    pub(crate) metrics: Vec<Step<MeterProviderBuilder>>,
    pub(crate) views: Vec<Step<MeterProviderBuilder>>,
    pub(crate) logs: Vec<Step<LoggerProviderBuilder>>,
}

impl Setup {
    /// A set-up that uses only the variables.
    pub fn new() -> Self {
        Self::default()
    }

    /// The name of the program. Without it, it is `OTEL_SERVICE_NAME` or `agent_framework`.
    pub fn service_name(mut self, name: impl Into<String>) -> Self {
        self.service.name = Some(name.into());
        self
    }

    /// The version of the program. Without it, it is `OTEL_SERVICE_VERSION` or the version of this library.
    pub fn service_version(mut self, version: impl Into<String>) -> Self {
        self.service.version = Some(version.into());
        self
    }

    /// Says more about the program, for example where it runs.
    pub fn resource_attributes(mut self, attributes: impl IntoIterator<Item = KeyValue>) -> Self {
        self.service.attributes.extend(attributes);
        self
    }

    /// The address for all telemetry. With HTTP, each kind gets its own path below it. A variable for one kind, for example
    /// `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`, wins over it.
    pub fn otlp_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.otlp.endpoint = Some(endpoint.into());
        self
    }

    /// The protocol for all telemetry.
    pub fn otlp_protocol(mut self, protocol: Protocol) -> Self {
        self.otlp.protocol = Some(protocol);
        self
    }

    /// The headers for all telemetry. They replace `OTEL_EXPORTER_OTLP_HEADERS`, also when there are none in it.
    ///
    /// With [`otlp_endpoint`](Self::otlp_endpoint) they go only to that service: telemetry that a variable sends to another one goes
    /// without them.
    pub fn otlp_headers<N, V>(mut self, headers: impl IntoIterator<Item = (N, V)>) -> Self
    where
        N: Into<String>,
        V: Into<Secret>,
    {
        let headers = headers.into_iter();
        let headers = headers.map(|(name, value)| (name.into(), value.into()));
        self.otlp.headers = Some(headers.collect());
        self
    }

    /// The longest time for one request.
    pub const fn otlp_timeout(mut self, timeout: Duration) -> Self {
        self.otlp.timeout = Some(timeout);
        self
    }

    /// How the bodies are made smaller. [`Compression::None`] wins over a variable too.
    pub const fn otlp_compression(mut self, compression: Compression) -> Self {
        self.otlp.compression = Some(compression);
        self
    }

    /// The only certificates that the program trusts, as a text in the PEM format. It replaces the file of
    /// `OTEL_EXPORTER_OTLP_CERTIFICATE`. Without both, the program trusts the certificates of the system.
    pub fn otlp_certificate(mut self, pem: impl Into<Vec<u8>>) -> Self {
        self.otlp.tls.trusted = Some(pem.into());
        self
    }

    /// The certificate of the program and its key, as texts in the PEM format, for a service that asks who calls. They replace the files
    /// of `OTEL_EXPORTER_OTLP_CLIENT_CERTIFICATE` and `OTEL_EXPORTER_OTLP_CLIENT_KEY`.
    pub fn otlp_identity(mut self, certificate: impl Into<Vec<u8>>, key: &Secret) -> Self {
        self.otlp.tls.identity = Some(Identity {
            certificate: certificate.into(),
            key: key.expose().as_bytes().to_vec(),
        });
        self
    }

    /// Also tells private data: messages, instructions, arguments, results and texts of errors.
    pub const fn sensitive_data(mut self, is_on: bool) -> Self {
        self.switches.sensitive = Some(is_on);
        self
    }

    /// Sends each message as an event too, when private data is allowed.
    pub const fn message_events(mut self, is_on: bool) -> Self {
        self.switches.message_events = Some(is_on);
        self
    }

    /// Writes all telemetry also to the standard output.
    pub const fn console(mut self, is_on: bool) -> Self {
        self.console = Some(is_on);
        self
    }

    /// Sends all telemetry also to the extension of VS Code on this computer.
    pub const fn vs_code_port(mut self, port: u16) -> Self {
        self.vs_code_port = Some(port);
        self
    }

    /// Adds an own exporter for spans.
    pub fn span_exporter(mut self, exporter: impl SpanExporter + 'static) -> Self {
        let step = move |builder: TracerProviderBuilder| builder.with_batch_exporter(exporter);
        self.spans.push(Box::new(step));
        self
    }

    /// Adds an own exporter for measurements.
    pub fn metric_exporter(mut self, exporter: impl PushMetricExporter) -> Self {
        self.metrics.push(periodic(exporter));
        self
    }

    /// Adds an own exporter for log lines and messages.
    pub fn log_exporter(mut self, exporter: impl LogExporter + 'static) -> Self {
        let step = move |builder: LoggerProviderBuilder| builder.with_batch_exporter(exporter);
        self.logs.push(Box::new(step));
        self
    }

    /// Changes or drops measurements, for example with [`only_framework`](crate::only_framework).
    pub fn view(
        mut self,
        view: impl Fn(&Instrument) -> Option<Stream> + Send + Sync + 'static,
    ) -> Self {
        let step = move |builder: MeterProviderBuilder| builder.with_view(view);
        self.views.push(Box::new(step));
        self
    }

    /// Finds out what [`start`](Self::start) will do, and does nothing.
    ///
    /// # Errors
    ///
    /// A variable or a value of the program is not valid.
    pub fn plan(&self, settings: &Settings) -> Result<Plan> {
        let mut targets = self.otlp.targets(settings)?;
        let port = or_nothing(settings, "VS_CODE_EXTENSION_PORT", self.vs_code_port);
        targets.extend(port.into_iter().flat_map(vs_code));
        let console = or_nothing(settings, "ENABLE_CONSOLE_EXPORTERS", self.console);
        Ok(Plan {
            targets,
            console: console.unwrap_or(false),
            resource: self.service.resource(settings),
        })
    }

    /// Switches the telemetry on and starts the exporters. Do it one time, inside a runtime of tokio.
    ///
    /// After [`Telemetry::disable`] it starts nothing.
    ///
    /// # Errors
    ///
    /// A variable or a value of the program is not valid, or there is no runtime.
    pub fn start(self, telemetry: &Telemetry) -> Result<Exporters> {
        // Nothing changes when the values are wrong.
        let plan = self.plan(telemetry.settings())?;
        telemetry.enable(self.switches);
        if telemetry.is_disabled() {
            return Ok(Exporters::default());
        }
        Exporters::start(self, plan, telemetry)
    }
}

/// A setting that is not needed for the work of the program. A wrong value counts as missing, with a warning.
fn or_nothing<T: SettingValue>(settings: &Settings, name: &str, given: Option<T>) -> Option<T> {
    settings.get(name, given).unwrap_or_else(|error| {
        // Safe in a log: `message` has the name of the variable, and never its value.
        warn!("{} It is ignored.", error.message());
        None
    })
}
