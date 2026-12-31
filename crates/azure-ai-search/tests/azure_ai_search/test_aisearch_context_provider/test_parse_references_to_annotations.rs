//! References of the service as citations.

use agent_framework_types::Annotation;
use serde_json::{Value, json};

use crate::support::context::{answer, citations, read_answer};

const NONE: [Annotation; 0] = [];

#[tokio::test]
async fn test_none_references() {
    assert_eq!(citations(Value::Null).await, NONE);
}

#[tokio::test]
async fn test_empty_references() {
    assert_eq!(citations(json!([])).await, NONE);
}

#[tokio::test]
async fn test_search_index_reference_captures_doc_key() {
    let reference =
        json!({ "type": "searchIndex", "id": "ref-1", "activitySource": 0, "docKey": "doc-1" });
    let found = citations(json!([reference])).await;
    assert_eq!(found.len(), 1);
    let expected = json!({
        "type": "citation",
        "url": "",
        "title": "ref-1",
        "additional_properties": {
            "reference_id": "ref-1",
            "reference_type": "searchIndex",
            "activity_source": 0,
            "doc_key": "doc-1",
        },
    });
    assert_eq!(json!(found[0]), expected);
}

#[tokio::test]
async fn test_web_reference_with_url_and_title() {
    let found = citations(json!([{
        "type": "web",
        "id": "ref-2",
        "activitySource": 0,
        "url": "https://example.com/page",
        "title": "Example Page",
    }]));
    let found = found.await;
    assert_eq!(found[0].url(), Some("https://example.com/page"));
    assert_eq!(found[0].title(), Some("Example Page"));
    assert_eq!(found[0].0["additional_properties"]["reference_type"], "web");
}

#[tokio::test]
async fn test_blob_reference_extracts_blob_url() {
    let url = "https://storage.blob.core.windows.net/doc.pdf";
    let reference =
        json!({ "type": "azureBlob", "id": "ref-3", "activitySource": 0, "blobUrl": url });
    let found = citations(json!([reference])).await;
    assert_eq!(found[0].url(), Some(url));
    assert_eq!(
        found[0].0["additional_properties"]["reference_type"],
        "azureBlob"
    );
}

#[tokio::test]
async fn test_source_data_and_reranker_score() {
    let found = citations(json!([{
        "type": "searchIndex",
        "id": "ref-4",
        "activitySource": 0,
        "sourceData": { "chunk": "some text" },
        "rerankerScore": 0.95,
    }]));
    let found = found.await;
    let more = &found[0].0["additional_properties"];
    assert_eq!(more["source_data"], json!({ "chunk": "some text" }));
    assert_eq!(more["reranker_score"], 0.95);
}

/// An annotation is JSON, so the content has the original.
#[tokio::test]
async fn test_raw_representation_stores_original_ref() {
    let reference = json!({ "type": "searchIndex", "id": "ref-5", "activitySource": 0, "new": 1 });
    let text = json!([{ "type": "text", "text": "answer" }]);
    let found = read_answer(answer(text, json!([reference]))).await;
    let raw = found[0].contents[0]
        .raw
        .get::<Vec<agent_framework_types::JsonMap>>();
    assert_eq!(json!(raw.unwrap()), json!([reference]));
    let citation = &found[0].contents[0].annotations.as_ref().unwrap()[0];
    let more = &citation.0["additional_properties"];
    assert_eq!(more["service_properties"], json!({ "new": 1 }));
}

#[tokio::test]
async fn test_remote_sharepoint_captures_sensitivity_label() {
    let found = citations(json!([{
        "type": "remoteSharePoint",
        "id": "ref-6",
        "activitySource": 0,
        "webUrl": "https://sp.example.com/doc",
        "searchSensitivityLabelInfo": {
            "displayName": "Confidential",
            "sensitivityLabelId": "lbl-1",
            "isEncrypted": true,
        },
    }]));
    let found = found.await;
    assert_eq!(found[0].url(), Some("https://sp.example.com/doc"));
    let expected = json!({
        "display_name": "Confidential",
        "sensitivity_label_id": "lbl-1",
        "is_encrypted": true,
    });
    assert_eq!(
        found[0].0["additional_properties"]["sensitivity_label"],
        expected
    );
}

#[tokio::test]
async fn test_multiple_references() {
    let found = citations(json!([
        { "type": "searchIndex", "id": "ref-a", "activitySource": 0 },
        { "type": "web", "id": "ref-b", "activitySource": 1, "url": "https://example.com" },
    ]));
    let found = found.await;
    let sources = found.iter();
    let sources = sources.map(|it| it.0["additional_properties"]["activity_source"].as_u64());
    assert_eq!(sources.collect::<Vec<_>>(), [Some(0), Some(1)]);
}
