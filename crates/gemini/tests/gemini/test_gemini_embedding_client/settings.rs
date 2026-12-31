use std::sync::Arc;

use agent_framework_core::Secret;
use agent_framework_gemini::embedding::DEFAULT_MODEL;
use serde_json::json;

use super::{DEVELOPER, VERTEX, builder_in, get, injected, own, query, vectors};
use crate::service::Service;

#[test]
fn test_explicit_api_key_unwrapped() {
    let builders = [
        builder_in(&[]).api_key("explicit-key"),
        builder_in(&[]).api_key(Secret::from("explicit-key")),
    ];
    for builder in builders {
        let service = Service::whole(vectors(json!([[0.1]])));
        let client = own(builder, &service).unwrap();
        get(&client, "text", &query()).unwrap();
        let headers = service.request().headers;
        assert_eq!(headers["x-goog-api-key"], "explicit-key");
        assert!(headers.contains_key("x-goog-api-client"));
        assert_eq!(client.service_url(), DEVELOPER);
    }
}

#[test]
fn test_embedding_uses_google_settings_only() {
    let variables = [
        ("GEMINI_API_KEY", "gemini-key"),
        ("GOOGLE_API_KEY", "google-key"),
        ("GEMINI_EMBEDDING_MODEL", "gemini-embedding-001"),
        ("GOOGLE_EMBEDDING_MODEL", "gemini-embedding-2"),
        ("GOOGLE_MODEL", "gemini-2.5-flash"),
    ];
    let service = Service::whole(vectors(json!([[0.1]])));
    let client = own(builder_in(&variables), &service).unwrap();
    assert_eq!(client.model(), "gemini-embedding-2");
    get(&client, "text", &query()).unwrap();
    assert_eq!(service.request().headers["x-goog-api-key"], "google-key");
    let other = builder_in(&variables).model("gemini-embedding-2-preview");
    let other = other.transport(service).build().unwrap();
    assert_eq!(other.model(), "gemini-embedding-2-preview");
}

#[test]
fn test_gemini_only_environment_is_not_supported() {
    let variables = [
        ("GEMINI_API_KEY", "legacy-key"),
        ("GEMINI_EMBEDDING_MODEL", "gemini-embedding-001"),
    ];
    let service = Service::default();
    let error = own(builder_in(&variables), &service).unwrap_err();
    assert!(error.message().contains("GOOGLE_API_KEY"));
    let client = builder_in(&variables).transport(service).build().unwrap();
    assert_eq!(client.model(), "gemini-embedding-2");
}

#[test]
fn test_gemini_embedding_2_is_default() {
    assert_eq!(injected(&Service::default()).model(), "gemini-embedding-2");
    assert_eq!(DEFAULT_MODEL, "gemini-embedding-2");
}

#[test]
fn test_blank_model_setting_rejected() {
    let builder = builder_in(&[("GOOGLE_EMBEDDING_MODEL", " ")]);
    let error = builder.transport(Service::default()).build().unwrap_err();
    assert!(error.message().contains("model must be a non-empty string"));
}

/// A client with these settings signs in with a token, and names the project.
fn assert_vertex(mode: &str) {
    let variables = [
        (mode, "true"),
        ("GOOGLE_CLOUD_PROJECT", "project"),
        ("GOOGLE_CLOUD_LOCATION", "global"),
    ];
    let service = Service::whole(json!({"embedding": {"values": [0.1]}}));
    let builder = builder_in(&variables).credentials(Arc::<str>::from("test-token"));
    let client = own(builder, &service).unwrap();
    assert_eq!(client.service_url(), VERTEX);
    get(&client, "text", &query()).unwrap();
    let request = service.request();
    let model = "publishers/google/models/gemini-embedding-2:embedContent";
    assert_eq!(
        request.path,
        format!("v1beta1/projects/project/locations/global/{model}")
    );
    assert_eq!(request.headers["authorization"], "Bearer test-token");
    assert!(!request.headers.contains_key("x-goog-api-key"));
}

#[test]
fn test_vertex_ai_settings_reuse_chat_auth() {
    assert_vertex("GOOGLE_GENAI_USE_VERTEXAI");
}

#[test]
fn test_enterprise_settings_use_current_sdk_mode() {
    assert_vertex("GOOGLE_GENAI_USE_ENTERPRISE");
}

#[test]
fn test_conflicting_enterprise_flags_raise() {
    let builder = builder_in(&[
        ("GOOGLE_API_KEY", "test-key"),
        ("GOOGLE_GENAI_USE_ENTERPRISE", "true"),
        ("GOOGLE_GENAI_USE_VERTEXAI", "false"),
    ]);
    let error = own(builder, &Service::default()).unwrap_err();
    assert!(error.message().contains("cannot disagree"));
}

#[test]
fn test_missing_auth_and_incomplete_vertex_config_raise() {
    let error = own(builder_in(&[]), &Service::default()).unwrap_err();
    assert!(error.message().contains("requires an API key"));
    let half = builder_in(&[
        ("GOOGLE_GENAI_USE_VERTEXAI", "true"),
        ("GOOGLE_CLOUD_PROJECT", "project"),
    ]);
    let error = own(half, &Service::default()).unwrap_err();
    let text = "requires both GOOGLE_CLOUD_PROJECT and GOOGLE_CLOUD_LOCATION";
    assert!(error.message().contains(text));
}

#[test]
fn test_injected_vertex_client_controls_service_url() {
    let builder = builder_in(&[]).vertex_transport(Service::default());
    let client = builder.vertexai(false).build().unwrap();
    assert_eq!(client.service_url(), VERTEX);
}

#[test]
fn test_injected_sdk_client_ignores_invalid_connection_settings() {
    for name in ["GOOGLE_GENAI_USE_ENTERPRISE", "GOOGLE_GENAI_USE_VERTEXAI"] {
        let model = ("GOOGLE_EMBEDDING_MODEL", "gemini-embedding-2-preview");
        let builder = builder_in(&[(name, "not-a-bool"), model]);
        let client = builder.transport(Service::default()).build().unwrap();
        assert_eq!(client.service_url(), DEVELOPER);
        assert_eq!(client.model(), "gemini-embedding-2-preview");
    }
}

#[test]
fn test_injected_sdk_client_without_mode_uses_explicit_mode() {
    let builder = || {
        let builder = builder_in(&[("GOOGLE_GENAI_USE_VERTEXAI", "not-a-bool")]);
        builder.transport(Service::default())
    };
    for builder in [builder().enterprise(true), builder().vertexai(true)] {
        assert_eq!(builder.build().unwrap().service_url(), VERTEX);
    }
}

/// The connection that the client made ends with it. A transport of the program works on.
#[test]
fn test_close_only_closes_owned_sdk_client() {
    let service = Service::whole(vectors(json!([[0.1]])));
    let owned = own(builder_in(&[]).api_key("test-key"), &service).unwrap();
    assert_eq!(service.holders(), 2);
    drop(owned);
    assert_eq!(service.holders(), 1);
    drop(injected(&service));
    get(&injected(&service), "text", &query()).unwrap();
}
