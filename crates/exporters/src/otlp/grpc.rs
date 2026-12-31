//! Requests with gRPC.

use http::HeaderMap;
use opentelemetry_otlp::tonic_types::metadata::MetadataMap;
use opentelemetry_otlp::{Compression as Wire, WithExportConfig, WithTonicConfig};
use tonic::transport::ClientTlsConfig;

use super::{Compression, Target};

/// Sets up a builder for a target.
///
/// The library adds the headers of the variables of the process by itself, also when the program gave others or none. So the last step
/// before sending puts exactly our headers there.
pub(super) fn configure<B: WithExportConfig + WithTonicConfig>(builder: B, target: &Target) -> B {
    let headers = MetadataMap::from_headers(target.headers.clone());
    let replace = move |mut request: tonic::Request<()>| {
        *request.metadata_mut() = headers.clone();
        Ok(request)
    };
    let builder = builder
        .with_endpoint(target.endpoint.clone())
        .with_timeout(target.timeout)
        .with_interceptor(replace);
    let builder = match target.compression {
        Compression::Gzip => builder.with_compression(Wire::Gzip),
        Compression::None => builder,
    };
    let is_safe = target.endpoint.get(..8);
    if is_safe.is_some_and(|start| start.eq_ignore_ascii_case("https://")) {
        // Without this the library trusts no certificate at all.
        builder.with_tls_config(ClientTlsConfig::new().with_enabled_roots())
    } else {
        builder
    }
}

/// The headers cannot be sent when gRPC uses one of them itself.
pub(super) fn is_allowed(headers: &HeaderMap) -> bool {
    !headers.contains_key("te") && !headers.contains_key(http::header::CONTENT_TYPE)
}
