//! Requests with HTTP.

use std::fmt;
use std::io::{Read as _, Write as _};

use agent_framework_core::telemetry::Origin;
use agent_framework_core::types::{Error, ErrorKind, Result};
use async_trait::async_trait;
use flate2::read::GzDecoder;
use flate2::write::{GzEncoder, ZlibEncoder};
use http::header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE, USER_AGENT};
use http::{HeaderMap, HeaderValue, Request, Response, Uri};
use opentelemetry_http::{Bytes, HttpClient, HttpError};
use opentelemetry_otlp::{WithExportConfig, WithHttpConfig};
use tokio::runtime::Handle;

use super::{Compression, Target, tls};

pub(super) fn configure<B: WithExportConfig + WithHttpConfig>(
    builder: B,
    target: &Target,
    runtime: &Handle,
) -> Result<B> {
    // The library writes the address that it knows into its log. So it knows only the place, and the sender has the address.
    let place = Origin::of(&target.endpoint).ok_or_else(wrong_address)?;
    Ok(builder
        .with_endpoint(place.url)
        .with_timeout(target.timeout)
        .with_http_client(Sender::new(target, runtime)?))
}

fn wrong_address() -> Error {
    let text = "The address for the telemetry is not valid.";
    Error::new(ErrorKind::InvalidValue, text)
}

/// The address without its user, and the header that says who the user is.
fn read_address(client: &reqwest::Client, address: &str) -> Option<(Uri, Option<HeaderValue>)> {
    let mut request = client.post(address).build().ok()?;
    let login = request.headers_mut().remove(AUTHORIZATION);
    Some((request.url().as_str().parse().ok()?, login))
}

/// The library writes the error into its log.
fn without_address(error: HttpError) -> HttpError {
    match error.downcast::<reqwest::Error>() {
        Ok(error) => error.without_url().into(),
        Err(other) => other,
    }
}

/// Sends the bodies. The library works on a thread of its own, and the request runs on the runtime of the program.
struct Sender {
    client: reqwest::Client,
    address: Uri,
    runtime: Handle,
    headers: HeaderMap,
    compression: Compression,
}

/// Without the address, because it can hold a key.
impl fmt::Debug for Sender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sender").finish_non_exhaustive()
    }
}

impl Sender {
    fn new(target: &Target, runtime: &Handle) -> Result<Self> {
        let mut client = reqwest::Client::builder()
            // Another address must not get the headers.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(target.timeout);
        if let Some(text) = &target.tls.trusted {
            let what = "trusted certificate";
            tls::check(text, what)?;
            let trusted = reqwest::Certificate::from_pem_bundle(text);
            client = client.tls_certs_only(trusted.map_err(|_| tls::wrong(what))?);
        }
        if let Some(own) = &target.tls.identity {
            let text = [own.certificate.as_slice(), b"\n", own.key.as_slice()].concat();
            let identity = reqwest::Identity::from_pem(&text);
            client =
                client.identity(identity.map_err(|_| tls::wrong("own certificate or its key"))?);
        }
        let client = client.build().map_err(|error| {
            let text = "The HTTP client for the telemetry did not start.";
            Error::new(ErrorKind::Integration, text).with_source(error)
        })?;
        let (address, login) = read_address(&client, &target.endpoint).ok_or_else(wrong_address)?;
        let mut headers = target.headers.clone();
        if let Some(login) = login {
            headers.insert(AUTHORIZATION, login);
        }
        Ok(Self {
            client,
            address,
            runtime: runtime.clone(),
            headers,
            compression: target.compression,
        })
    }

    /// The library adds the headers of the variables of the process by itself, also when the program gave others or none. So only what
    /// describes the body stays from it.
    fn headers(&self, made: &HeaderMap) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for name in [CONTENT_TYPE, CONTENT_ENCODING, USER_AGENT] {
            if let Some(value) = made.get(&name) {
                headers.insert(name, value.clone());
            }
        }
        headers.extend(self.headers.clone());
        headers
    }

    /// The library knows no deflate, and it takes a compression of the variables of the process also when the program wants none. So the
    /// body gets its form here.
    fn compress(&self, request: &mut Request<Bytes>) -> std::io::Result<()> {
        // Another crate of the program can switch on the compression of the library.
        match request.headers_mut().remove(CONTENT_ENCODING) {
            None => {}
            Some(form) if form == "gzip" => {
                let mut plain = Vec::new();
                GzDecoder::new(&**request.body()).read_to_end(&mut plain)?;
                *request.body_mut() = plain.into();
            }
            Some(form) => {
                request.headers_mut().insert(CONTENT_ENCODING, form);
                return Ok(());
            }
        }
        let level = flate2::Compression::default();
        let (form, body) = match self.compression {
            Compression::None => return Ok(()),
            Compression::Gzip => {
                let mut writer = GzEncoder::new(Vec::new(), level);
                writer.write_all(request.body())?;
                ("gzip", writer.finish()?)
            }
            Compression::Deflate => {
                let mut writer = ZlibEncoder::new(Vec::new(), level);
                writer.write_all(request.body())?;
                ("deflate", writer.finish()?)
            }
        };
        let form = HeaderValue::from_static(form);
        request.headers_mut().insert(CONTENT_ENCODING, form);
        *request.body_mut() = body.into();
        Ok(())
    }
}

#[async_trait]
impl HttpClient for Sender {
    async fn send_bytes(
        &self,
        mut request: Request<Bytes>,
    ) -> std::result::Result<Response<Bytes>, HttpError> {
        let headers = self.headers(request.headers());
        *request.headers_mut() = headers;
        *request.uri_mut() = self.address.clone();
        self.compress(&mut request)?;
        let client = self.client.clone();
        let work = async move {
            let answer = HttpClient::send_bytes(&client, request).await;
            answer.map_err(without_address)
        };
        self.runtime.spawn(work).await?
    }
}
