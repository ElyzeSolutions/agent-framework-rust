//! `packages/gemini/tests/gemini/test_gemini_embedding_client.py`

use std::sync::Arc;

use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings, IntoInputs};
use agent_framework_core::types::{Content, ErrorKind, Result, UsageDetails};
use agent_framework_core::{Environment, Secret, ToolContext};
use agent_framework_gemini::embedding::{
    DEFAULT_MODEL, GeminiEmbeddingClient, GeminiEmbeddingClientBuilder, TaskType, together,
};
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, InMemoryStore, UpsertOptions,
};
use http::StatusCode;
use serde_json::{Value, json};

use crate::service::{Answer, Service, map, run};

fn environment(variables: &[(&str, &str)]) -> Environment {
    let add = |all: Environment, (name, value): &(&str, &str)| all.with(*name, *value);
    variables.iter().fold(Environment::empty(), add)
}

fn builder_in(variables: &[(&str, &str)]) -> GeminiEmbeddingClientBuilder {
    GeminiEmbeddingClient::builder().environment(environment(variables))
}

/// A client that makes its own connection, which goes to this service.
fn own(builder: GeminiEmbeddingClientBuilder, service: &Service) -> Result<GeminiEmbeddingClient> {
    let service = service.clone();
    builder.connect_with(move |_| Ok(service)).build()
}

fn injected(service: &Service) -> GeminiEmbeddingClient {
    builder_in(&[]).transport(service.clone()).build().unwrap()
}

fn vertex(service: &Service) -> GeminiEmbeddingClient {
    let builder = builder_in(&[]).vertex_transport(service.clone());
    builder.build().unwrap()
}

fn task(task: TaskType) -> EmbeddingOptions {
    EmbeddingOptions::new().with("task_type", task)
}

fn query() -> EmbeddingOptions {
    task(TaskType::RetrievalQuery)
}

fn get(
    client: &GeminiEmbeddingClient,
    inputs: impl IntoInputs,
    options: &EmbeddingOptions,
) -> Result<Embeddings> {
    run(client.embed(&inputs.into_inputs(), options))
}

/// The client refuses the request with this text, and sends nothing.
fn assert_refused(inputs: impl IntoInputs, options: &EmbeddingOptions, text: &str) {
    let service = Service::default();
    let error = get(&injected(&service), inputs, options).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains(text), "{error}");
    assert_eq!(service.requests().len(), 0);
}

/// The answer of the service with these vectors.
fn vectors(vectors: Value) -> Value {
    let vectors = vectors.as_array().unwrap().iter();
    let embeddings: Vec<_> = vectors.map(|vector| json!({"values": vector})).collect();
    json!({"embeddings": embeddings})
}

fn body(answer: Value) -> Answer {
    Answer::Body(StatusCode::OK, answer.to_string())
}

/// The numbers of all vectors.
fn numbers(embeddings: &Embeddings) -> Value {
    let numbers = |item: &agent_framework_core::embedding::Embedding| {
        let numbers = item.vector.to_f32().unwrap();
        // The numbers of the tests have one decimal place.
        let numbers = numbers
            .iter()
            .map(|number| (f64::from(*number) * 10.0).round() / 10.0);
        Value::from(numbers.collect::<Vec<_>>())
    };
    embeddings.items.iter().map(numbers).collect()
}

/// The texts in one request to the Developer API.
fn texts(body: &Value) -> Vec<&str> {
    let requests = body["requests"].as_array().unwrap().iter();
    let text = |request: &'_ Value| request["content"]["parts"][0]["text"].as_str().is_some();
    assert!(body["requests"].as_array().unwrap().iter().all(text));
    requests
        .map(|request| request["content"]["parts"][0]["text"].as_str().unwrap())
        .collect()
}

fn image() -> Content {
    Content::data(b"image", "image/png")
}

fn picture() -> Value {
    json!({"inlineData": {"data": "aW1hZ2U=", "mimeType": "image/png"}})
}

fn captioned(caption: &str) -> Content {
    together([Content::text(caption), image()]).unwrap()
}

const DEVELOPER: &str = "https://generativelanguage.googleapis.com";
const VERTEX: &str = "https://aiplatform.googleapis.com";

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

#[test]
fn test_batch_result_options_usage_and_metadata() {
    let item = |values: Value, tokens: f64, truncated: bool| {
        let statistics = json!({"tokenCount": tokens, "truncated": truncated});
        json!({"values": values, "statistics": statistics})
    };
    let service = Service::whole(json!({
        "embeddings": [item(json!([0.1, 0.2]), 3.0, false), item(json!([0.3, 0.4]), 4.0, true)],
        "metadata": {"billableCharacterCount": 16},
    }));
    let options = task(TaskType::RetrievalDocument).model("gemini-embedding-2-preview");
    let options = options.dimensions(2).with("title", "Document title");
    let result = get(&injected(&service), ["first", "second"], &options).unwrap();
    assert_eq!(result.options.as_ref(), Some(&options));
    assert_eq!(numbers(&result), json!([[0.1, 0.2], [0.3, 0.4]]));
    for (item, truncated) in result.items.iter().zip([false, true]) {
        assert_eq!(item.vector.dimensions(), Some(2));
        assert_eq!(item.model.as_deref(), Some("gemini-embedding-2-preview"));
        assert_eq!(item.additional_properties["truncated"], truncated);
    }
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 7);
    assert_eq!(result.usage, Some(usage.with(UsageDetails::TOTAL, 7)));
    assert_eq!(
        result.additional_properties,
        map(json!({"billable_character_count": 16}))
    );
    let path = "v1/models/gemini-embedding-2-preview:batchEmbedContents";
    assert_eq!(service.request().path, path);
    let body = &service.bodies()[0];
    let expected = [
        "title: Document title | text: first",
        "title: Document title | text: second",
    ];
    assert_eq!(texts(body), expected);
    let request = body["requests"][0].as_object().unwrap();
    assert_eq!(request["outputDimensionality"], 2);
    assert!(!request.contains_key("taskType") && !request.contains_key("title"));
}

#[test]
fn test_text_requires_task_type_on_every_call() {
    let text = "task_type is required for text embeddings";
    assert_refused("document", &EmbeddingOptions::new(), text);
    assert_refused("query", &EmbeddingOptions::new().dimensions(768), text);
}

#[test]
fn test_media_parts_need_no_task_and_are_not_prefixed() {
    for mime_type in ["image/png", "audio/mpeg", "video/mp4", "application/pdf"] {
        let service = Service::whole(vectors(json!([[0.1]])));
        let media = Content::data(b"media", mime_type);
        let options = EmbeddingOptions::new().dimensions(1);
        let result = get(&injected(&service), media, &options).unwrap();
        assert_eq!(numbers(&result), json!([[0.1]]));
        let expected = json!({"requests": [{
            "model": "models/gemini-embedding-2",
            "content": {"parts": [{"inlineData": {"data": "bWVkaWE=", "mimeType": mime_type}}]},
            "outputDimensionality": 1,
        }]});
        assert_eq!(service.bodies(), [expected]);
    }
}

#[test]
fn test_mixed_batch_preserves_multimodal_content_and_input_order() {
    let service = Service::whole(vectors(json!([[0.1], [0.2], [0.3]])));
    let address = "gs://example/document.pdf";
    let pdf = Content::uri(address, Some("application/pdf")).unwrap();
    let inputs = vec![
        Content::text("Find a dog"),
        captioned("An image of a dog"),
        pdf,
    ];
    let result = get(&injected(&service), inputs, &query().dimensions(1)).unwrap();
    assert_eq!(numbers(&result), json!([[0.1], [0.2], [0.3]]));
    let requests = &service.bodies()[0]["requests"];
    let parts = |index: usize| &requests[index]["content"]["parts"];
    assert_eq!(
        *parts(0),
        json!([{"text": "task: search result | query: Find a dog"}])
    );
    assert_eq!(*parts(1), json!([{"text": "An image of a dog"}, picture()]));
    let file = json!({"fileUri": address, "mimeType": "application/pdf"});
    assert_eq!(*parts(2), json!([{"fileData": file}]));
}

#[test]
fn test_multimodal_only_rejects_task_type() {
    assert_refused(
        image(),
        &query(),
        "omit it when embedding only multimodal content",
    );
}

#[test]
fn test_text_only_sdk_content_must_use_string_with_task() {
    for contents in [vec![Content::text("text")], vec![]] {
        let error = together(contents).unwrap_err();
        let text = "requires a media part; pass text as str with task_type";
        assert!(error.message().contains(text));
    }
}

#[test]
fn test_unsupported_embedding_input_is_rejected() {
    let input = Content::function_result("call", "123");
    let text = "Unsupported embedding input at index 0";
    assert_refused(input, &EmbeddingOptions::new(), text);
}

#[test]
fn test_text_task_instructions() {
    for (task_type, expected) in [
        ("RETRIEVAL_DOCUMENT", "title: none | text: value"),
        ("RETRIEVAL_QUERY", "task: search result | query: value"),
        (
            "QUESTION_ANSWERING",
            "task: question answering | query: value",
        ),
        ("FACT_VERIFICATION", "task: fact checking | query: value"),
        (
            "CODE_RETRIEVAL_QUERY",
            "task: code retrieval | query: value",
        ),
        ("CLASSIFICATION", "task: classification | query: value"),
        ("CLUSTERING", "task: clustering | query: value"),
        (
            "SEMANTIC_SIMILARITY",
            "task: sentence similarity | query: value",
        ),
    ] {
        let service = Service::whole(vectors(json!([[0.1]])));
        let options = EmbeddingOptions::new().with("task_type", task_type);
        let result = get(&injected(&service), "value", &options).unwrap();
        assert_eq!(numbers(&result), json!([[0.1]]));
        assert_eq!(texts(&service.bodies()[0]), [expected]);
        assert_eq!(service.bodies()[0]["requests"][0].get("taskType"), None);
    }
}

#[test]
fn test_embedding_2_rejects_unsupported_task_type() {
    for name in ["UNKNOWN", ""] {
        let options = EmbeddingOptions::new().with("task_type", name);
        assert_refused("text", &options, "Unsupported Gemini embedding task_type");
    }
}

/// In Rust the size is a number without a sign, so only zero is left.
#[test]
fn test_invalid_dimensions_rejected_before_sdk_call() {
    assert_refused(
        "text",
        &query().dimensions(0),
        "dimensions must be a positive integer",
    );
}

#[test]
fn test_title_requires_retrieval_document() {
    let titled = |options: EmbeddingOptions, title: &str| options.with("title", title);
    assert_refused(
        "text",
        &titled(EmbeddingOptions::new(), "name"),
        "title requires",
    );
    assert_refused("text", &titled(query(), "name"), "title requires");
    let blank = titled(task(TaskType::RetrievalDocument), " ");
    assert_refused("text", &blank, "title must be a non-empty string");

    let service = Service::whole(vectors(json!([[0.1]])));
    let options = titled(task(TaskType::RetrievalDocument), "name");
    get(&injected(&service), "text", &options).unwrap();
    assert_eq!(texts(&service.bodies()[0]), ["title: name | text: text"]);
}

#[test]
fn test_model_override_must_be_nonempty_string() {
    for model in ["", " "] {
        assert_refused(
            "text",
            &query().model(model),
            "model must be a non-empty string",
        );
    }
}

#[test]
fn test_other_embedding_models_are_rejected() {
    let text = "use gemini-embedding-2 or gemini-embedding-2-preview";
    for model in [
        "gemini-embedding-001",
        "gemini-embedding-2-other",
        "models/gemini-embedding-2",
    ] {
        let builder = builder_in(&[]).model(model).transport(Service::default());
        assert!(builder.build().unwrap_err().message().contains(text));
        assert_refused("text", &query().model(model), text);
    }
}

#[test]
fn test_empty_input_avoids_sdk_and_feature_mark() {
    let service = Service::default();
    let result = get(
        &injected(&service),
        Vec::<Content>::new(),
        &EmbeddingOptions::new(),
    );
    let result = result.unwrap();
    assert_eq!(result.items.len(), 0);
    assert_eq!(result.usage, None);
    assert_eq!(service.requests().len(), 0);
}

/// The client refuses this answer to a request with some inputs.
fn assert_invalid(answer: Value, inputs: &[&str], options: &EmbeddingOptions, text: &str) {
    let service = Service::whole(answer);
    let error = get(&injected(&service), inputs.to_vec(), options).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_missing_or_wrong_number_of_embeddings_rejected() {
    for answer in [
        json!({"embeddings": null}),
        vectors(json!([])),
        vectors(json!([[0.1]])),
        vectors(json!([[0.1], [0.2], [0.3]])),
    ] {
        assert_invalid(answer, &["one", "two"], &query(), "vectors for 2 inputs");
    }
}

#[test]
fn test_malformed_response_or_partial_enterprise_batch_rejected() {
    assert_invalid(Value::Null, &["one"], &query(), "invalid response");

    let service = Service::new([
        body(json!({"embedding": {"values": [0.1]}})),
        body(json!({})),
    ]);
    let error = get(&vertex(&service), ["one", "two"], &query()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.message().contains("vectors for 1 inputs"));
    assert_eq!(service.requests().len(), 2);
}

/// JSON has no `NaN` and no infinite number. A number that no `f32` can hold takes their place.
#[test]
fn test_invalid_vector_rejected() {
    for vector in [
        json!([]),
        json!([1e300]),
        json!(["not a number"]),
        json!([true]),
        json!(null),
    ] {
        assert_invalid(
            vectors(json!([vector])),
            &["text"],
            &query(),
            "invalid vector",
        );
    }
}

#[test]
fn test_invalid_token_count_rejected() {
    for count in [json!(-1), json!("many"), json!(true)] {
        let item = json!({"values": [0.1], "statistics": {"tokenCount": count}});
        let answer = json!({"embeddings": [item]});
        assert_invalid(answer, &["text"], &query(), "invalid token count");
    }
}

#[test]
fn test_dimension_mismatch_rejected() {
    let answer = vectors(json!([[0.1]]));
    assert_invalid(answer, &["text"], &query().dimensions(2), "requested 2");
}

#[test]
fn test_partial_or_fractional_statistics_do_not_report_incorrect_usage() {
    let counted = |count: Value| json!({"values": [0.1], "statistics": {"tokenCount": count}});
    for answer in [
        json!({"embeddings": [counted(json!(3.0)), counted(json!(1.5))]}),
        json!({"embeddings": [counted(json!(3.0)), {"values": [0.2]}]}),
        vectors(json!([[0.1], [0.2]])),
    ] {
        let service = Service::whole(answer);
        let result = get(&injected(&service), ["one", "two"], &query()).unwrap();
        assert_eq!(result.usage, None);
    }
}

#[test]
fn test_sdk_errors_are_translated() {
    let refused =
        |status, text: &str| Service::refusing(status, json!({"error": {"message": text}}));
    for (service, kind) in [
        (
            refused(401, "unauthorized"),
            ErrorKind::IntegrationInvalidAuth,
        ),
        (refused(403, "forbidden"), ErrorKind::IntegrationInvalidAuth),
        (
            refused(400, "bad request"),
            ErrorKind::IntegrationInvalidRequest,
        ),
        (
            refused(429, "rate limit"),
            ErrorKind::IntegrationInvalidRequest,
        ),
        (refused(500, "server error"), ErrorKind::Integration),
        (Service::new([Answer::Lost]), ErrorKind::Integration),
    ] {
        let error = get(&injected(&service), "text", &query()).unwrap_err();
        assert_eq!(error.kind(), kind);
        assert!(error.message().contains("Gemini embeddings"));
        assert!(std::error::Error::source(&error).is_some());
    }
}

#[test]
fn test_google_genai_serializes_embedding_request() {
    let item = json!({"values": [0.1, 0.2], "statistics": {"tokenCount": 2}});
    let service = Service::whole(json!({"embeddings": [item, item]}));
    let options = query().dimensions(2);
    let result = get(&injected(&service), ["one", "two"], &options).unwrap();
    assert_eq!(numbers(&result), json!([[0.1, 0.2], [0.1, 0.2]]));
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 4);
    assert_eq!(result.usage, Some(usage.with(UsageDetails::TOTAL, 4)));
    assert!(service.request().path.ends_with(":batchEmbedContents"));
    let request = |text: &str| {
        json!({
            "model": "models/gemini-embedding-2",
            "content": {"parts": [{"text": format!("task: search result | query: {text}")}]},
            "outputDimensionality": 2,
        })
    };
    assert_eq!(
        service.bodies(),
        [json!({"requests": [request("one"), request("two")]})]
    );
}

#[test]
fn test_vector_search_tool_routes_document_and_query_tasks_to_gemini() {
    let answer = || body(vectors(json!([[0.5, 0.5]])));
    let service = Service::new([answer(), answer()]);
    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("vector", 2),
    ];
    let notes = Definition::new(fields).unwrap();
    let notes = Collection::<Value>::open(&InMemoryStore::new(), "notes", notes).unwrap();
    let notes = notes.with_embedder(injected(&service));
    run(async {
        notes.ensure_exists().await.unwrap();
        let options = UpsertOptions::new().embedding(task(TaskType::RetrievalDocument));
        let note = json!({"id": "one", "vector": "A note"});
        notes.upsert_with(&[note], &options).await.unwrap();
        let search = SearchTool::new(notes)
            .embedding(query())
            .top(1)
            .build()
            .unwrap();
        let words = map(json!({"query": "Find the note"}));
        let found = search.invoke(words, ToolContext::default()).await.unwrap();
        assert!(format!("{found:?}").contains("one"));
    });
    let bodies = service.bodies();
    assert_eq!(texts(&bodies[0]), ["title: none | text: A note"]);
    assert_eq!(
        texts(&bodies[1]),
        ["task: search result | query: Find the note"]
    );
    assert!(
        bodies
            .iter()
            .all(|body| body["requests"][0]["outputDimensionality"] == 2)
    );
}

#[test]
fn test_google_genai_serializes_multimodal_aggregate_without_task_prefix() {
    let service = Service::new([
        body(vectors(json!([[0.1]]))),
        body(vectors(json!([[0.1], [0.1]]))),
    ]);
    let client = injected(&service);
    let dog = || captioned("An image of a dog");
    let alone = get(&client, dog(), &EmbeddingOptions::new().dimensions(1)).unwrap();
    assert_eq!(numbers(&alone), json!([[0.1]]));
    let mixed = vec![Content::text("Find the dog"), dog()];
    let mixed = get(&client, mixed, &query().dimensions(1)).unwrap();
    assert_eq!(numbers(&mixed), json!([[0.1], [0.1]]));

    let bodies = service.bodies();
    let request = &bodies[0]["requests"][0];
    let parts = json!([{"text": "An image of a dog"}, picture()]);
    assert_eq!(request["content"]["parts"], parts);
    assert_eq!(request.get("taskType"), None);
    assert_eq!(
        texts(&bodies[1]),
        [
            "task: search result | query: Find the dog",
            "An image of a dog"
        ]
    );
}

#[test]
fn test_google_genai_enterprise_embeds_texts_separately() {
    let answer = |number: usize| {
        body(json!({
            "embedding": {"values": [number]},
            "metadata": {"billableCharacterCount": 5},
        }))
    };
    let service = Service::new((1..=5).map(answer));
    let client = vertex(&service);
    let options = task(TaskType::RetrievalDocument)
        .with("title", "Heading")
        .dimensions(1);
    let result = get(&client, ["first", "second"], &options).unwrap();
    assert_eq!(numbers(&result), json!([[1.0], [2.0]]));
    assert_eq!(
        result.additional_properties,
        map(json!({"billable_character_count": 10}))
    );
    let mixed = || captioned("Unprefixed caption");
    let media = get(&client, mixed(), &EmbeddingOptions::new().dimensions(1)).unwrap();
    assert_eq!(numbers(&media), json!([[3.0]]));
    let batch = vec![Content::text("Find the image"), mixed()];
    let batch = get(&client, batch, &query().dimensions(1)).unwrap();
    assert_eq!(numbers(&batch), json!([[4.0], [5.0]]));

    assert!(
        service
            .requests()
            .iter()
            .all(|request| request.path.ends_with(":embedContent"))
    );
    let text = |text: &str| json!([{"text": text}]);
    let caption = || json!([{"text": "Unprefixed caption"}, picture()]);
    let expected = [
        text("title: Heading | text: first"),
        text("title: Heading | text: second"),
        caption(),
        text("task: search result | query: Find the image"),
        caption(),
    ];
    let size = json!({"outputDimensionality": 1});
    let expected =
        expected.map(|parts| json!({"content": {"parts": parts}, "embedContentConfig": size}));
    assert_eq!(service.bodies(), expected);
}
