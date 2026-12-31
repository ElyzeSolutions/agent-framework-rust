use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{Content, UsageDetails};
use agent_framework_gemini::embedding::{TaskType, together};
use serde_json::{Value, json};

use super::{
    assert_refused, body, builder_in, captioned, get, image, injected, numbers, picture, query,
    task, texts, vectors, vertex,
};
use crate::service::{Service, map};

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
    let process = FreshProcess::start();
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
    assert_eq!(process.token(), None);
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
