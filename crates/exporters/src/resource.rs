//! Who sends the telemetry.

use agent_framework_core::Settings;
use opentelemetry::KeyValue;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::resource::TelemetryResourceDetector;

use crate::pairs;

/// What the program says about itself.
#[derive(Default)]
pub(crate) struct Service {
    pub name: Option<String>,
    pub version: Option<String>,
    pub attributes: Vec<KeyValue>,
}

impl Service {
    /// The variables are the lowest layer, then the attributes of the program, then the name and the version.
    pub(crate) fn resource(&self, settings: &Settings) -> Resource {
        let marker = KeyValue::new("microsoft.agent-framework", "True");
        let listed = settings.text("OTEL_RESOURCE_ATTRIBUTES");
        let listed = pairs::read(listed.as_deref().unwrap_or_default());
        let listed = listed
            .into_iter()
            .map(|(name, value)| KeyValue::new(name, value));
        let value = |given: &Option<String>, variable: &str, usual: &str| {
            let given = given.clone().or_else(|| settings.text(variable));
            given.unwrap_or_else(|| usual.to_owned())
        };
        let name = value(&self.name, "OTEL_SERVICE_NAME", "agent_framework");
        let version = env!("CARGO_PKG_VERSION");
        let version = value(&self.version, "OTEL_SERVICE_VERSION", version);
        Resource::builder_empty()
            .with_detector(Box::new(TelemetryResourceDetector))
            .with_attribute(marker)
            .with_attributes(listed)
            .with_attributes(self.attributes.iter().cloned())
            .with_attribute(KeyValue::new("service.name", name))
            .with_attribute(KeyValue::new("service.version", version))
            .build()
    }
}
