//! The sign-in at Google Cloud. The keys are made by the test.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent_framework_core::Environment;
use agent_framework_gemini::credentials::GoogleCredentials;
use agent_framework_transport::{BearerToken as _, Transport};
use aws_lc_rs::encoding::AsDer as _;
use aws_lc_rs::rsa::{KeyPair, KeySize};
use aws_lc_rs::signature::{KeyPair as _, RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use crate::service::{Answer, Service, run};

/// A file that is gone after the test.
struct Temporary(PathBuf);

impl Temporary {
    fn new(text: &str) -> Self {
        let name = format!("gemini-test-{}.json", uuid::Uuid::new_v4().simple());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, text).unwrap();
        Self(path)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.0));
    }
}

struct Google {
    service: Service,
    addresses: Arc<Mutex<Vec<String>>>,
    credentials: GoogleCredentials,
    /// The file must live as long as the credentials.
    _file: Option<Temporary>,
}

fn google(environment: Environment, service: Service) -> Google {
    let addresses = Arc::new(Mutex::new(Vec::new()));
    let (seen, transport) = (Arc::clone(&addresses), service.clone());
    let credentials = GoogleCredentials::connected(environment, move |address| {
        seen.lock().unwrap().push(address.to_owned());
        Ok(Arc::new(transport.clone()) as Arc<dyn Transport>)
    });
    Google {
        service,
        addresses,
        credentials,
        _file: None,
    }
}

fn with_file(file: Temporary, service: Service) -> Google {
    let path = file.0.to_str().unwrap();
    let environment = Environment::empty().with("GOOGLE_APPLICATION_CREDENTIALS", path);
    Google {
        _file: Some(file),
        ..google(environment, service)
    }
}

fn token(seconds: u64) -> Service {
    let answer = json!({"access_token": "ya29.token", "expires_in": seconds});
    let answer = || Answer::Body(http::StatusCode::OK, answer.to_string());
    Service::new([answer(), answer()])
}

impl Google {
    fn token(&self) -> Result<String, String> {
        let token = run(self.credentials.token());
        token
            .map(|token| token.to_string())
            .map_err(|error| error.to_string())
    }

    fn form(&self) -> Vec<(String, String)> {
        let body = self.service.requests().remove(0).body;
        let body = String::from_utf8(body.to_vec()).unwrap();
        let decode = |text: &str| {
            let text = percent_encoding::percent_decode_str(text);
            text.decode_utf8().unwrap().into_owned()
        };
        let fields = body.split('&').map(|field| field.split_once('=').unwrap());
        fields
            .map(|(name, value)| (decode(name), decode(value)))
            .collect()
    }
}

fn person() -> Temporary {
    let file = json!({
        "type": "authorized_user",
        "client_id": "id",
        "client_secret": "s&cret",
        "refresh_token": "1//refresh",
    });
    Temporary::new(&file.to_string())
}

#[test]
fn a_person_signs_in_with_the_file_of_gcloud() {
    let google = with_file(person(), token(3600));
    assert_eq!(google.token().unwrap(), "ya29.token");
    assert_eq!(
        *google.addresses.lock().unwrap(),
        ["https://oauth2.googleapis.com"]
    );
    assert_eq!(google.service.request().path, "token");
    let expected = [
        ("grant_type", "refresh_token"),
        ("client_id", "id"),
        ("client_secret", "s&cret"),
        ("refresh_token", "1//refresh"),
    ];
    let expected = expected.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(google.form(), expected);
}

#[test]
fn a_service_account_signs_its_request() {
    let key = KeyPair::generate(KeySize::Rsa2048).unwrap();
    let der = key.as_der().unwrap();
    let text = STANDARD.encode(der.as_ref());
    let lines: Vec<_> = text
        .as_bytes()
        .chunks(64)
        .map(String::from_utf8_lossy)
        .collect();
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        lines.join("\n")
    );
    let file = json!({
        "type": "service_account",
        "client_email": "robot@example.test",
        "private_key": pem,
        "private_key_id": "key-1",
        "token_uri": "https://login.example.test/some/token",
    });
    let file = Temporary::new(&file.to_string());
    let google = with_file(file, token(3600));
    assert_eq!(google.token().unwrap(), "ya29.token");
    assert_eq!(
        *google.addresses.lock().unwrap(),
        ["https://login.example.test"]
    );
    assert_eq!(google.service.request().path, "some/token");
    let form = google.form();
    assert_eq!(form[0].1, "urn:ietf:params:oauth:grant-type:jwt-bearer");
    let (signed, signature) = form[1].1.rsplit_once('.').unwrap();
    let signature = URL_SAFE_NO_PAD.decode(signature).unwrap();
    let public = UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key.public_key());
    public.verify(signed.as_bytes(), &signature).unwrap();
    let read = |text: &str| -> Value {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(text).unwrap()).unwrap()
    };
    let (header, claims) = signed.split_once('.').unwrap();
    assert_eq!(
        read(header),
        json!({"alg": "RS256", "typ": "JWT", "kid": "key-1"})
    );
    let claims = read(claims);
    assert_eq!(claims["iss"], "robot@example.test");
    assert_eq!(claims["aud"], "https://login.example.test/some/token");
    let time = |name: &str| claims[name].as_u64().unwrap();
    assert_eq!(time("exp") - time("iat"), 3600);
}

#[test]
fn a_program_at_google_asks_the_metadata_server() {
    let google = google(Environment::empty(), token(3600));
    assert_eq!(google.token().unwrap(), "ya29.token");
    assert_eq!(
        *google.addresses.lock().unwrap(),
        ["http://metadata.google.internal"]
    );
    let request = google.service.request();
    assert_eq!(request.headers["metadata-flavor"], "Google");
    assert!(request.path.ends_with("service-accounts/default/token"));
}

#[test]
fn without_any_credentials_the_error_says_what_to_do() {
    let google = google(Environment::empty(), Service::new([Answer::Lost]));
    assert!(
        google
            .token()
            .unwrap_err()
            .contains("GOOGLE_APPLICATION_CREDENTIALS")
    );
}

#[test]
fn a_named_file_must_be_there() {
    let name = "/no/such/file.json";
    let environment = Environment::empty().with("GOOGLE_APPLICATION_CREDENTIALS", name);
    let error = google(environment, Service::default()).token().unwrap_err();
    assert!(error.contains(name) && error.contains("cannot be read"));
}

#[test]
fn many_requests_share_one_token() {
    let google = with_file(person(), token(3600));
    run(async {
        let ask = (0..50).map(|_| google.credentials.token());
        for token in futures_util::future::join_all(ask).await {
            assert_eq!(token.unwrap().as_ref(), "ya29.token");
        }
    });
    assert_eq!(google.service.requests().len(), 1);
}

#[test]
fn a_token_that_ends_soon_is_replaced() {
    let google = with_file(person(), token(200));
    google.token().unwrap();
    google.token().unwrap();
    assert_eq!(google.service.requests().len(), 2);
}

/// The one that asks for the token goes away. The next one asks again.
#[test]
fn a_dropped_refresh_blocks_nobody() {
    let google = with_file(person(), token(3600));
    drop(google.credentials.token());
    run(async {
        let mut first = google.credentials.token();
        futures_util::future::select(&mut first, std::future::ready(())).await;
    });
    assert_eq!(google.token().unwrap(), "ya29.token");
}

#[test]
fn no_error_repeats_a_secret() {
    let refusal = json!({"error": "invalid_grant", "error_description": "Token has been revoked."});
    let google_says = with_file(person(), Service::refusing(400, refusal));
    let error = google_says.token().unwrap_err();
    assert!(error.contains("Token has been revoked.") && !error.contains("refresh"));

    for (text, reason) in [
        (r#"{"client_secret": "s&cret""#, "is not JSON"),
        (r#"{"client_secret": "s&cret"}"#, "has no field 'type'"),
        (
            r#"{"type": "external_account", "x": "s&cret"}"#,
            "external_account",
        ),
        (
            r#"{"type": "authorized_user", "client_secret": "s&cret"}"#,
            "client_id",
        ),
        (
            r#"{"type": "service_account", "client_email": "e", "private_key": "s&cret"}"#,
            "not an RSA key",
        ),
        (
            r#"{"type": "service_account", "client_email": "e", "private_key": "s&cret", "token_uri": "http://e/t"}"#,
            "no https address",
        ),
    ] {
        let file = Temporary::new(text);
        let google = with_file(file, Service::default());
        let error = google.token().unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert!(!error.contains("s&cret"));
        assert!(!format!("{:?}", google.credentials).contains("s&cret"));
    }
}
