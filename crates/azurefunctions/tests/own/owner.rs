//! A conversation belongs to the caller that started it.

use agent_framework_azurefunctions::{AppSettings, HttpRequest};
use agent_framework_durable::AddressVersion;
use agent_framework_hosting::Owner;
use agent_framework_hosting::web::OwnerRule;
use http::Method;
use http::request::Parts;
use serde_json::{Value, json};

use crate::host::{Echo, Host, app_with};

/// The sign-in writes the person into a header.
fn host(version: AddressVersion) -> Host {
    let person = |request: &Parts| {
        let id = request.headers.get("x-ms-client-principal-id")?;
        Owner::new(id.to_str().ok()?).ok()
    };
    let settings = AppSettings {
        address_version: version,
        owner: Some(OwnerRule::new(person)),
        ..AppSettings::default()
    };
    Host::new(app_with(settings, [Echo::named("writer")]))
}

async fn send(host: &Host, person: &str, body: &Value) -> (u16, Value) {
    let request = HttpRequest::new(Method::POST, "https://example.test/api/agents/writer/run")
        .with_header("Content-Type", "application/json")
        .with_header("X-MS-CLIENT-PRINCIPAL-ID", person)
        .with_body(body.to_string());
    let reply = host.run("writer", &request).await;
    let body = serde_json::from_str(&reply.body).unwrap();
    (reply.status.as_u16(), body)
}

/// Both people get the same kind of answer, so nobody sees that the other one has a conversation with this id.
#[tokio::test]
async fn the_id_of_another_person_is_another_conversation() {
    for version in [AddressVersion::V1, AddressVersion::V2] {
        let host = host(version);
        let question = json!({"message": "Hello", "sessionId": "order-7"});

        for person in ["anna", "ben", "anna"] {
            let (status, body) = send(&host, person, &question).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body["sessionId"], "order-7");
        }

        let entities: Vec<_> = host.signals().into_iter().map(|one| one.entity).collect();
        assert_ne!(entities[0], entities[1]);
        assert_eq!(entities[0], entities[2]);
        for entity in entities {
            assert!(entity.name().starts_with(version.prefix()));
            let key = entity.key();
            assert!(!key.contains("anna") && !key.contains("order-7"), "{key}");
        }
    }
}

#[tokio::test]
async fn a_person_goes_on_with_a_new_conversation() {
    for version in [AddressVersion::V1, AddressVersion::V2] {
        let host = host(version);
        let (_, first) = send(&host, "anna", &json!({"message": "one"})).await;

        let again = json!({"message": "two", "sessionId": first["sessionId"]});
        let (status, second) = send(&host, "anna", &again).await;

        assert_eq!(status, 200, "{second}");
        assert_eq!(second["sessionId"], first["sessionId"]);
        let signals = host.signals();
        assert_eq!(signals[0].entity, signals[1].entity);
    }
}

#[tokio::test]
async fn a_caller_without_a_sign_in_is_refused() {
    let host = host(AddressVersion::V1);

    let (status, body) = send(&host, " ", &json!({"message": "Hello"})).await;

    assert_eq!(status, 401);
    assert_eq!(body["error"], "The caller is not signed in.");
    let tool = json!({"name": "writer", "arguments": {"query": "Hello"}});
    host.tool("writer", &tool).await.unwrap_err();
    assert!(host.signals().is_empty());
}

/// The host writes the headers of the request into the context of the tool.
#[tokio::test]
async fn a_tool_has_the_same_conversations() {
    let host = host(AddressVersion::V1);
    let question = json!({"message": "Hello", "sessionId": "order-7"});
    send(&host, "anna", &question).await;

    for person in ["anna", "ben"] {
        let context = json!({
            "name": "writer",
            "arguments": {"query": "Hello", "sessionId": "order-7"},
            "transport": {
                "name": "http-streamable",
                "properties": {"headers": {"X-Ms-Client-Principal-Id": person}},
            },
        });
        host.tool("writer", &context).await.unwrap();
    }

    let signals = host.signals();
    assert_eq!(signals[0].entity, signals[1].entity);
    assert_ne!(signals[0].entity, signals[2].entity);
}
