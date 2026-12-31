use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_framework_aws::{
    CredentialError, CredentialSource, Credentials, EnvironmentCredentials, Login, Profile,
    SigningTransport, UsualCredentials, credentials_from,
};
use agent_framework_core::{Clock, Environment, Settings};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse, http_date, short_time,
};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use serde_json::Value;

const SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";

struct At(u64);

impl Clock for At {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(self.0)
    }
}

#[derive(Clone, Default)]
struct Service(Arc<Mutex<Vec<TransportRequest>>>);

impl Transport for Service {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.0.lock().unwrap().push(request);
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), Body::full("{}"));
        Box::pin(async { Ok(answer) })
    }
}

fn keys() -> Credentials {
    Credentials::new("AKIDEXAMPLE", SECRET)
}

fn login(source: impl CredentialSource + 'static) -> Login {
    Login::Keys(Arc::new(source))
}

async fn send(
    signer: SigningTransport,
    seen: &Service,
    request: TransportRequest,
) -> Result<HeaderMap, TransportError> {
    signer.send(request).await?;
    Ok(seen.0.lock().unwrap().pop().unwrap().headers)
}

fn signer(address: &str, region: &str, login: Login) -> (SigningTransport, Service) {
    let service = Service::default();
    let signer = SigningTransport::new(Arc::new(service.clone()), address, region, login).unwrap();
    (signer, service)
}

/// The fixture comes from botocore 1.45.11.
#[tokio::test]
async fn a_signature_is_the_one_of_the_official_package() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("sigv4.json")).unwrap();
    assert_eq!(cases.len(), 4);
    for case in cases {
        let text = |name: &str| case[name].as_str().unwrap().to_owned();
        let url = text("url");
        let (scheme, rest) = url.split_once("://").unwrap();
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let mut keys = keys();
        if let Some(token) = case["token"].as_str() {
            keys = keys.with_session_token(token);
        }
        let address = format!("{scheme}://{host}");
        let (signer, service) = signer(&address, &text("region"), login(keys));
        let signer = signer
            .with_service(text("service"))
            .with_clock(At(1_798_678_923));
        let method: Method = text("method").parse().unwrap();
        let mut request = TransportRequest::new(method, path, text("body"));
        for (name, value) in case["headers"].as_object().unwrap() {
            let name: HeaderName = name.parse().unwrap();
            request
                .headers
                .insert(name, value.as_str().unwrap().parse().unwrap());
        }
        // A proxy can change this one, so it is not signed.
        request
            .headers
            .insert("user-agent", HeaderValue::from_static("a test"));
        let sent = send(signer, &service, request).await.unwrap();
        assert_eq!(sent["authorization"], text("authorization"), "{url}");
        assert_eq!(sent["x-amz-date"], text("date"));
        assert_eq!(
            sent.get("x-amz-security-token")
                .map(|it| it.to_str().unwrap()),
            case["token"].as_str()
        );
        assert!(sent["authorization"].is_sensitive());
    }
}

/// Two examples from the documentation of Amazon Web Services.
#[tokio::test]
async fn a_signature_is_the_one_of_the_documentation() {
    let (signer, service) = signer("https://example.amazonaws.com", "us-east-1", login(keys()));
    let vanilla = signer.with_service("service").with_clock(At(1_440_938_160));
    let request = TransportRequest::new(Method::GET, "", "");
    let sent = send(vanilla, &service, request).await.unwrap();
    let signature = "Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31";
    let line = sent["authorization"].to_str().unwrap();
    assert!(line.ends_with(signature), "{line}");

    let (signer, service) = self::signer("https://iam.amazonaws.com", "us-east-1", login(keys()));
    let list = signer.with_service("iam").with_clock(At(1_440_938_160));
    let mut request =
        TransportRequest::new(Method::GET, "?Version=2010-05-08&Action=ListUsers", "");
    let form = HeaderValue::from_static("application/x-www-form-urlencoded; charset=utf-8");
    request.headers.insert("content-type", form);
    let sent = send(list, &service, request).await.unwrap();
    let signature = "Signature=5d672d79c15b13162d9279b0855cfba6789a8edb4c82c400e06b5924a6f2b5d7";
    let line = sent["authorization"].to_str().unwrap();
    assert!(line.ends_with(signature), "{line}");
}

#[tokio::test]
async fn a_path_of_the_address_is_signed() {
    let line = async |address: &str, path: &str| {
        let (signer, service) = signer(address, "us-east-1", login(keys()));
        let request = TransportRequest::new(Method::POST, path, "{}");
        let sent = send(signer.with_clock(At(1_440_938_160)), &service, request).await;
        sent.unwrap()["authorization"].clone()
    };
    let one = line("https://gate.example/aws/", "model/a/converse").await;
    let two = line("https://GATE.example:443", "aws/model/a/converse").await;
    assert_eq!(one, two);
}

#[tokio::test]
async fn an_api_key_is_a_bearer_token() {
    let login = Login::Bearer("bedrock-key".into());
    let (signer, service) = signer("https://example.com", "us-east-1", login);
    let request = TransportRequest::new(Method::POST, "model/a/converse", "{}");
    let sent = send(signer, &service, request).await.unwrap();
    assert_eq!(sent["authorization"], "Bearer bedrock-key");
    assert!(sent["authorization"].is_sensitive());
    assert_eq!(sent.len(), 1);
}

#[tokio::test]
async fn a_login_of_the_program_stays() {
    let (signer, service) = signer("https://example.com", "us-east-1", login(keys()));
    let mut request = TransportRequest::new(Method::POST, "model/a/converse", "{}");
    let own = HeaderValue::from_static("Bearer gateway");
    request.headers.insert("authorization", own);
    let sent = send(signer, &service, request).await.unwrap();
    assert_eq!(sent["authorization"], "Bearer gateway");
    assert_eq!(sent.len(), 1);
}

#[tokio::test]
async fn keys_of_the_environment_are_read_for_each_request() {
    let environment = Environment::empty()
        .with("AWS_ACCESS_KEY_ID", "AKID")
        .with("AWS_SECRET_ACCESS_KEY", "hidden")
        .with("AWS_SESSION_TOKEN", "");
    let settings = Settings::new("BEDROCK_").with_environment(environment);
    let found = EnvironmentCredentials::new(&settings).credentials().await;
    let found = found.unwrap();
    assert_eq!(found.access_key_id, "AKID");
    assert_eq!(found.secret_access_key.expose(), "hidden");
    assert!(found.session_token.is_none());
    assert!(!format!("{found:?}").contains("hidden"));
}

#[tokio::test]
async fn a_missing_key_is_named() {
    let environment = Environment::empty().with("AWS_ACCESS_KEY_ID", "AKID");
    let settings = Settings::new("").with_environment(environment);
    let source = login(EnvironmentCredentials::new(&settings));
    let (signer, service) = signer("https://example.com", "us-east-1", source);
    let request = TransportRequest::new(Method::POST, "model/a/converse", "{}");
    let error = send(signer, &service, request).await.unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::Credential);
    assert!(error.to_string().contains("AWS_SECRET_ACCESS_KEY"));
    assert!(service.0.lock().unwrap().is_empty());
}

struct Refusing;

impl CredentialSource for Refusing {
    fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
        Box::pin(async { Err("the role is gone".into()) })
    }
}

#[tokio::test]
async fn a_source_of_the_program_can_fail() {
    let (signer, service) = signer("https://example.com", "us-east-1", login(Refusing));
    let request = TransportRequest::new(Method::POST, "model/a/converse", "{}");
    let error = send(signer, &service, request).await.unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::Credential);
    // Its text can hold a secret, so it is only the cause.
    assert!(!error.to_string().contains("the role is gone"));
    let cause = std::error::Error::source(&error).unwrap();
    assert_eq!(cause.to_string(), "the role is gone");
}

#[tokio::test]
async fn a_key_that_no_header_can_have_is_not_shown() {
    for login in [
        login(Credentials::new("bad\nid", SECRET)),
        login(keys().with_session_token("bad\ntoken")),
        Login::Bearer("bad\nkey".into()),
    ] {
        let (signer, service) = signer("https://example.com", "us-east-1", login);
        let request = TransportRequest::new(Method::POST, "model/a/converse", "{}");
        let error = send(signer, &service, request).await.unwrap_err();
        assert_eq!(error.kind(), TransportErrorKind::Credential);
        let text = format!("{error} {error:?}");
        assert!(!text.contains("bad"), "{text}");
        assert!(!text.contains(SECRET));
    }
}

#[test]
fn an_address_that_is_no_server_is_refused() {
    for address in ["", "example.com", "ftp://example.com", "/path", "https://"] {
        let inner = Arc::new(Service::default());
        let made = SigningTransport::new(inner, address, "us-east-1", login(keys()));
        assert!(made.is_err(), "{address}");
    }
}

/// The keys of the environment win, and half a key there is an error.
#[tokio::test]
async fn the_usual_keys_come_from_the_environment_or_from_a_profile() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("keys");
    let text =
        "[work]\naws_access_key_id=file\naws_secret_access_key=private\naws_session_token=token\n";
    std::fs::write(&file, text).unwrap();
    let find = async |variables: &[(&str, &str)]| {
        let start = Environment::empty()
            .with("AWS_PROFILE", "work")
            .with("AWS_SHARED_CREDENTIALS_FILE", file.to_str().unwrap());
        let environment = variables
            .iter()
            .fold(start, |all, (name, value)| all.with(*name, *value));
        let settings = Settings::new("BEDROCK_").with_environment(environment);
        let profile = Profile::find(None, &settings);
        UsualCredentials::new(&settings, profile)
            .credentials()
            .await
    };
    let found = find(&[]).await.unwrap();
    assert_eq!(found.access_key_id, "file");
    assert_eq!(found.session_token.unwrap().expose(), "token");
    let id = ("AWS_ACCESS_KEY_ID", "environment");
    let found = find(&[id, ("AWS_SECRET_ACCESS_KEY", "x")]).await.unwrap();
    assert_eq!(found.access_key_id, "environment");
    assert!(found.session_token.is_none());
    let error = find(&[id]).await.unwrap_err().to_string();
    assert!(error.contains("AWS_SECRET_ACCESS_KEY"), "{error}");
    let error = find(&[("AWS_PROFILE", "other")]).await.unwrap_err();
    let error = error.to_string();
    assert!(
        error.contains("AWS_ACCESS_KEY_ID") && error.contains("'other'"),
        "{error}"
    );
}

#[tokio::test]
async fn an_async_function_can_give_the_keys() {
    let source = credentials_from(async || Ok(keys()));
    assert_eq!(
        source.credentials().await.unwrap().access_key_id,
        "AKIDEXAMPLE"
    );
}

const NOW: u64 = 1_798_678_923;

/// A service that refuses a signature of another time than its own.
#[derive(Clone)]
struct Strict {
    seen: Arc<Mutex<Vec<String>>>,
    now: u64,
    code: Option<&'static str>,
    /// It refuses each request.
    is_closed: bool,
}

impl Strict {
    fn new(now: u64, code: Option<&'static str>) -> Self {
        Self {
            seen: Arc::default(),
            now,
            code,
            is_closed: false,
        }
    }

    fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

impl Transport for Strict {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        assert_eq!(request.body, "{}");
        let time = request.headers["x-amz-date"].to_str().unwrap().to_owned();
        let own = UNIX_EPOCH + Duration::from_secs(self.now);
        let is_good = !self.is_closed && time == short_time(own);
        self.seen.lock().unwrap().push(time);
        let mut headers = HeaderMap::new();
        headers.insert("date", http_date(own).parse().unwrap());
        if let Some(code) = self.code.filter(|_| !is_good) {
            headers.insert("x-amzn-errortype", HeaderValue::from_static(code));
        }
        let status = if is_good {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        let answer = TransportResponse::new(status, headers, Body::full("{}"));
        Box::pin(async { Ok(answer) })
    }
}

async fn status(signer: &SigningTransport) -> StatusCode {
    let request = TransportRequest::new(Method::POST, "model/a/converse", "{}");
    signer.send(request).await.unwrap().status
}

fn strict(service: &Strict) -> SigningTransport {
    let inner = Arc::new(service.clone());
    let signer = SigningTransport::new(inner, "https://example.com", "us-east-1", login(keys()));
    signer.unwrap().with_clock(At(NOW))
}

#[tokio::test]
async fn a_wrong_clock_is_corrected_one_time() {
    for code in [
        Some("InvalidSignatureException:http://a"),
        Some("RequestTimeTooSkewed"),
        None,
    ] {
        for now in [NOW + 86_400, NOW - 3_600] {
            let service = Strict::new(now, code);
            let signer = strict(&service);
            assert_eq!(status(&signer).await, StatusCode::OK);
            assert_eq!(service.count(), 2);
            // The next request has the right time at once.
            assert_eq!(status(&signer).await, StatusCode::OK);
            assert_eq!(service.count(), 3);
        }
    }
}

/// Another reason for a refusal is no reason to send a request two times.
#[tokio::test]
async fn a_refusal_for_another_reason_stays() {
    let service = Strict::new(NOW + 86_400, Some("AccessDeniedException"));
    assert_eq!(status(&strict(&service)).await, StatusCode::FORBIDDEN);
    assert_eq!(service.count(), 1);
    // The difference is small, so the key is wrong.
    let service = Strict::new(NOW + 60, Some("InvalidSignatureException"));
    assert_eq!(status(&strict(&service)).await, StatusCode::FORBIDDEN);
    assert_eq!(service.count(), 1);
}

/// A service that is still not content says nothing about the clock. The next request starts with the time of this machine.
#[tokio::test]
async fn a_second_refusal_is_the_answer() {
    let mut service = Strict::new(NOW + 86_400, None);
    service.is_closed = true;
    let signer = strict(&service);
    for count in [2, 4] {
        assert_eq!(status(&signer).await, StatusCode::FORBIDDEN);
        assert_eq!(service.count(), count);
    }
    let seen = service.seen.lock().unwrap();
    assert_eq!((&seen[0], &seen[1]), (&seen[2], &seen[3]));
}
