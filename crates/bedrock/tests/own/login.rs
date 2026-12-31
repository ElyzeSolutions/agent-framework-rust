//! Who the client is for the service, and where the service is.

use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_bedrock::{
    AwsSession, BedrockChatClient, Builder, CredentialError, CredentialSource, Credentials,
};
use agent_framework_core::Environment;
use agent_framework_core::types::ErrorKind;
use agent_framework_transport::BoxFuture;
use http::{HeaderMap, HeaderValue};

use crate::service::{Service, hello, says_hi, whole};

type Client = Builder<BedrockChatClient>;

fn environment(variables: &[(&str, &str)]) -> Environment {
    let start = Environment::empty().with("AWS_ACCESS_KEY_ID", "usual");
    let start = start.with("AWS_SECRET_ACCESS_KEY", "private");
    let add = |all: Environment, (name, value): &(&str, &str)| all.with(*name, *value);
    variables.iter().fold(start, add)
}

fn builder(variables: &[(&str, &str)]) -> Client {
    let builder = BedrockChatClient::builder().environment(environment(variables));
    builder.model("test-model")
}

/// The headers of one request.
async fn headers(builder: Client) -> HeaderMap {
    let service = Service::json(says_hi());
    let own = service.clone();
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    whole(&client, hello()).await.unwrap();
    service.requests().remove(0).headers
}

async fn login(builder: Client) -> String {
    let headers = headers(builder).await;
    let login = headers["authorization"].to_str().unwrap();
    let key = login.split_once("Credential=");
    key.map_or(login, |(_, key)| key.split('/').next().unwrap())
        .to_owned()
}

#[tokio::test]
async fn the_nearest_login_wins() {
    let own_keys = [
        ("BEDROCK_ACCESS_KEY", "own"),
        ("BEDROCK_SECRET_KEY", "private"),
    ];
    let key = ("AWS_BEARER_TOKEN_BEDROCK", "service-key");
    let session = || AwsSession::from(Credentials::new("session", "private"));

    assert_eq!(login(builder(&[])).await, "usual");
    assert_eq!(login(builder(&[key])).await, "Bearer service-key");
    let both = [own_keys[0], own_keys[1], key];
    assert_eq!(login(builder(&both)).await, "own");
    assert_eq!(login(builder(&both).session(session())).await, "session");
    let given = builder(&both).session(session());
    let given = given.access_key("given").secret_key("private");
    assert_eq!(login(given).await, "given");
    let given = builder(&both).session(session()).api_key("given-key");
    assert_eq!(login(given).await, "Bearer given-key");
}

#[tokio::test]
async fn half_a_key_is_no_key() {
    let given = builder(&[("BEDROCK_ACCESS_KEY", "own")]).access_key("given");
    assert_eq!(login(given).await, "usual");
    assert_eq!(login(builder(&[]).api_key("")).await, "usual");
}

#[tokio::test]
async fn a_missing_key_is_named_and_nothing_is_sent() {
    let service = Service::json(says_hi());
    let own = service.clone();
    let builder = BedrockChatClient::builder().environment(Environment::empty());
    let builder = builder.model("test-model").connect_with(|_| Ok(own));
    let error = whole(&builder.build().unwrap(), hello()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(error.message().contains("AWS_ACCESS_KEY_ID"), "{error}");
    assert!(service.requests().is_empty());
}

/// Other programs for Amazon find these files too.
#[tokio::test]
async fn a_profile_has_the_keys_and_the_region() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| {
        let file = folder.path().join(name);
        std::fs::write(&file, text).unwrap();
        file.to_str().unwrap().to_owned()
    };
    let keys = "[work]\naws_access_key_id=file\naws_secret_access_key=private\n";
    let keys = write("keys", keys);
    let config = write("config", "[profile work]\nregion=eu-west-3\n");
    let files = Environment::empty()
        .with("AWS_PROFILE", "work")
        .with("AWS_SHARED_CREDENTIALS_FILE", keys)
        .with("AWS_CONFIG_FILE", config);
    let from = |environment: Environment| {
        let builder = BedrockChatClient::builder().environment(environment);
        builder.model("test-model")
    };
    let line = headers(from(files.clone())).await["authorization"].clone();
    let line = line.to_str().unwrap();
    assert!(
        line.contains("Credential=file/") && line.contains("/eu-west-3/"),
        "{line}"
    );
    // What the environment says wins.
    let environment = files
        .with("AWS_REGION", "eu-west-1")
        .with("AWS_ACCESS_KEY_ID", "usual")
        .with("AWS_SECRET_ACCESS_KEY", "private");
    let line = headers(from(environment)).await["authorization"].clone();
    let line = line.to_str().unwrap();
    assert!(
        line.contains("Credential=usual/") && line.contains("/eu-west-1/"),
        "{line}"
    );
}

/// Keys of a role end after some time, so the source gives new ones.
#[tokio::test]
async fn a_source_is_asked_for_each_request() {
    #[derive(Default)]
    struct Role(AtomicUsize);

    impl CredentialSource for Role {
        fn credentials(&self) -> BoxFuture<'_, Result<Credentials, CredentialError>> {
            let count = self.0.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move { Ok(Credentials::new(format!("role-{count}"), "private")) })
        }
    }

    let service = Service::json(says_hi());
    let own = service.clone();
    let client = builder(&[]).credentials(Role::default());
    let client = client.connect_with(|_| Ok(own)).build().unwrap();
    for _ in 0..2 {
        whole(&client, hello()).await.unwrap();
    }
    let seen = service.requests();
    for (count, request) in seen.iter().enumerate() {
        let login = request.headers["authorization"].to_str().unwrap();
        assert!(login.contains(&format!("Credential=role-{count}/")));
    }
}

#[test]
fn no_text_about_a_client_shows_a_secret() {
    let headers = HeaderMap::from_iter([(
        "x-key".parse().unwrap(),
        HeaderValue::from_static("hidden-header"),
    )]);
    let builder = || {
        let builder = builder(&[("AWS_BEARER_TOKEN_BEDROCK", "hidden-variable")]);
        let builder = builder.access_key("id").secret_key("hidden-secret");
        let builder = builder.session_token("hidden-token");
        let url = "https://user:hidden-password@example.com/?sig=hidden-query";
        let builder = builder.base_url(url);
        builder.headers(headers.clone())
    };
    let session = AwsSession::from(Credentials::new("id", "hidden").with_session_token("hidden"));
    let texts = [
        format!("{:?}", builder()),
        format!("{:?}", builder().build().unwrap()),
        format!("{session:?}"),
        format!("{:?}", builder().api_key("hidden-key")),
    ];
    for text in texts {
        assert!(!text.contains("hidden"), "{text}");
    }
}

#[test]
fn the_region_and_the_settings_decide_the_address() {
    let address = |builder: Client| builder.build().unwrap().service_url().to_owned();
    let china = address(builder(&[("AWS_REGION", "cn-north-1")]));
    assert_eq!(china, "https://bedrock-runtime.cn-north-1.amazonaws.com.cn");
    let own = "https://bedrock.example.com/base";
    let given = builder(&[]).base_url("https://bedrock.example.com/base/");
    assert_eq!(address(given), own);
    let all = ("AWS_ENDPOINT_URL", "https://all.example.com");
    assert_eq!(address(builder(&[all])), all.1);
    let one = ("AWS_ENDPOINT_URL_BEDROCK_RUNTIME", own);
    assert_eq!(address(builder(&[all, one])), own);
}

/// The region is a part of the name of the host. With other letters the login would go to another server.
#[test]
fn a_region_with_other_letters_is_refused() {
    for region in ["example.com/", "a.b", "eu west", "x@y", "é"] {
        let error = builder(&[]).region(region).build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}

#[tokio::test]
async fn the_product_is_named_when_the_program_does_not_forbid_it() {
    let headers_of = async |variables: &[(&str, &str)]| {
        let own = HeaderMap::from_iter([(
            "user-agent".parse().unwrap(),
            HeaderValue::from_static("my-app"),
        )]);
        headers(builder(variables).headers(own)).await["user-agent"]
            .to_str()
            .unwrap()
            .to_owned()
    };
    let named = headers_of(&[]).await;
    assert!(named.contains("agent-framework") && named.contains("my-app"));
    let off = ("AGENT_FRAMEWORK_USER_AGENT_DISABLED", "true");
    assert_eq!(headers_of(&[off]).await, "my-app");
}
