//! What the program and the variables say about the targets.

use std::time::Duration;

use agent_framework_core::telemetry::Origin;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Secret, Settings};
use http::{HeaderMap, HeaderName, HeaderValue};
use opentelemetry_sdk::metrics::Temporality;

use super::{Compression, Identity, Protocol, Signal, Target, Tls, is_encrypted};
use crate::pairs;

const TIMEOUT: Duration = Duration::from_secs(10);

/// The values of the program. What is missing comes from the variables `OTEL_EXPORTER_OTLP_…`.
#[derive(Default)]
pub(crate) struct Options {
    pub endpoint: Option<String>,
    pub protocol: Option<Protocol>,
    pub headers: Option<Vec<(String, Secret)>>,
    pub timeout: Option<Duration>,
    pub compression: Option<Compression>,
    pub tls: Tls,
}

impl Options {
    /// Finds the target of each kind of telemetry. A kind without an address has none.
    pub(crate) fn targets(&self, settings: &Settings) -> Result<Vec<Target>> {
        let protocol = settings.get("OTEL_EXPORTER_OTLP_PROTOCOL", self.protocol)?;
        let protocol = protocol.unwrap_or_default();
        let base = self.endpoint.clone().filter(|text| !text.is_empty());
        let base = base.or_else(|| settings.text("OTEL_EXPORTER_OTLP_ENDPOINT"));
        let mut targets = Vec::new();
        for signal in Signal::ALL {
            let variable = Variables { settings, signal };
            // The address for one kind of telemetry is complete. HTTP adds a path only to the common one.
            let endpoint = match (variable.own("ENDPOINT"), &base) {
                (Some(own), _) => own,
                (None, None) => continue,
                (None, Some(base)) if protocol == Protocol::Http => {
                    format!("{}{}", base.trim_end_matches('/'), signal.path())
                }
                (None, Some(base)) => base.clone(),
            };
            let endpoint = variable.address(endpoint, protocol)?;
            let tls = if is_encrypted(&endpoint) {
                variable.tls(&self.tls)?
            } else {
                Tls::default()
            };
            targets.push(Target {
                signal,
                protocol,
                headers: self.headers(&variable, &endpoint, protocol)?,
                endpoint,
                timeout: variable.timeout(self.timeout)?,
                compression: variable.compression(self.compression)?,
                tls,
                temporality: temporality(settings)?,
            });
        }
        Ok(targets)
    }

    /// The headers of the program replace the common ones of the variables. The ones for this kind of telemetry come on top.
    fn headers(
        &self,
        variable: &Variables<'_>,
        endpoint: &str,
        protocol: Protocol,
    ) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        match (&self.headers, &self.endpoint) {
            (None, _) => {
                let list = variable.settings.text("OTEL_EXPORTER_OTLP_HEADERS");
                for (name, value) in pairs::read(list.as_deref().unwrap_or_default()) {
                    add(&mut headers, &name, &value)?;
                }
            }
            // A key for one service must not go to another one, only because a variable names another address.
            (Some(_), Some(home))
                if !is_same_place(&variable.address(home.clone(), protocol)?, endpoint) => {}
            (Some(given), _) => {
                for (name, value) in given {
                    add(&mut headers, name, value.expose())?;
                }
            }
        }
        let own = variable.own("HEADERS").unwrap_or_default();
        for (name, value) in pairs::read(&own) {
            add(&mut headers, &name, &value)?;
        }
        Ok(headers)
    }
}

/// The variables for one kind of telemetry.
struct Variables<'a> {
    settings: &'a Settings,
    signal: Signal,
}

impl Variables<'_> {
    fn name(&self, what: &str) -> String {
        format!("OTEL_EXPORTER_OTLP_{}_{what}", self.signal.variable())
    }

    fn own(&self, what: &str) -> Option<String> {
        self.settings.text(&self.name(what))
    }

    /// The own variable, or the common one.
    fn either(&self, what: &str) -> String {
        let own = self.name(what);
        if self.settings.text(&own).is_some() {
            own
        } else {
            format!("OTEL_EXPORTER_OTLP_{what}")
        }
    }

    /// The specification counts the variable in milliseconds.
    fn timeout(&self, given: Option<Duration>) -> Result<Duration> {
        if let Some(given) = given {
            return Ok(given);
        }
        let millis = self.settings.get::<u64>(&self.either("TIMEOUT"), None)?;
        Ok(millis.map_or(TIMEOUT, Duration::from_millis))
    }

    fn compression(&self, given: Option<Compression>) -> Result<Compression> {
        let compression = self.settings.get(&self.either("COMPRESSION"), given)?;
        Ok(compression.unwrap_or_default())
    }

    /// The certificates of the program, or the ones in the files that the variables name.
    fn tls(&self, given: &Tls) -> Result<Tls> {
        let trusted = match &given.trusted {
            Some(text) => Some(text.clone()),
            None => self.file("CERTIFICATE")?,
        };
        let identity = match &given.identity {
            Some(own) => Some(own.clone()),
            None => self.identity()?,
        };
        Ok(Tls { trusted, identity })
    }

    fn identity(&self) -> Result<Option<Identity>> {
        match (self.file("CLIENT_CERTIFICATE")?, self.file("CLIENT_KEY")?) {
            (None, None) => Ok(None),
            (Some(certificate), Some(key)) => Ok(Some(Identity { certificate, key })),
            _ => {
                let text = "A certificate of the program needs both variables, \
                            OTEL_EXPORTER_OTLP_CLIENT_CERTIFICATE and OTEL_EXPORTER_OTLP_CLIENT_KEY.";
                Err(Error::new(ErrorKind::InvalidValue, text))
            }
        }
    }

    /// The content of the file that a variable names.
    fn file(&self, what: &str) -> Result<Option<Vec<u8>>> {
        let name = self.either(what);
        let Some(path) = self.settings.text(&name) else {
            return Ok(None);
        };
        let content = std::fs::read(path).map_err(|error| {
            let text = format!("The file that the variable {name} names cannot be read.");
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        Ok(Some(content))
    }

    /// Checks an address. gRPC also takes one without a scheme, and it is safe without another word of the program.
    fn address(&self, address: String, protocol: Protocol) -> Result<String> {
        let address = if protocol == Protocol::Grpc && !address.contains("://") {
            let insecure = self.settings.text(&self.either("INSECURE"));
            let is_open = insecure.is_some_and(|text| text.trim().eq_ignore_ascii_case("true"));
            format!("{}://{address}", if is_open { "http" } else { "https" })
        } else {
            address
        };
        if Origin::of(&address).is_some() {
            return Ok(address);
        }
        // The address is not in the text, because it can hold a key.
        let signal = self.signal.variable().to_ascii_lowercase();
        let text = format!("The address for the {signal} is not one with `http` or `https`.");
        Err(Error::new(ErrorKind::InvalidValue, text))
    }
}

fn temporality(settings: &Settings) -> Result<Temporality> {
    let name = "OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE";
    let Some(text) = settings.text(name) else {
        return Ok(Temporality::default());
    };
    text.trim().to_ascii_lowercase().parse().map_err(|()| {
        let text = format!("The variable {name} is not `cumulative`, `delta` or `lowmemory`.");
        Error::new(ErrorKind::InvalidValue, text)
    })
}

fn add(headers: &mut HeaderMap, name: &str, value: &str) -> Result<()> {
    let wrong = |what: &str| {
        let text = format!("The {what} of the header '{name}' has a letter that is not allowed.");
        Error::new(ErrorKind::InvalidValue, text)
    };
    let key = HeaderName::try_from(name).map_err(|_| wrong("name"))?;
    let mut value = HeaderValue::try_from(value).map_err(|_| wrong("value"))?;
    value.set_sensitive(true);
    headers.insert(key, value);
    Ok(())
}

/// Scheme, host and port are the same.
fn is_same_place(one: &str, other: &str) -> bool {
    let place = |address: &str| {
        let origin = Origin::of(address)?;
        let scheme = origin.url.split(':').next()?.to_ascii_lowercase();
        Some((scheme, origin.host.to_ascii_lowercase(), origin.port))
    };
    place(one).is_some_and(|place_of_one| place(other) == Some(place_of_one))
}
