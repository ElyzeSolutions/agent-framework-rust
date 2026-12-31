//! `tests/cu/test_models.py`

mod test_document_entry {
    use agent_framework_contentunderstanding::{DocumentEntry, DocumentStatus};
    use serde_json::json;

    #[test]
    fn test_construction() {
        let json = json!({
            "status": "ready",
            "filename": "invoice.pdf",
            "media_type": "application/pdf",
            "analyzer_id": "prebuilt-documentSearch",
            "analyzed_at": "2026-01-01T00:00:00+00:00",
            "analysis_duration_s": 1.23,
            "upload_duration_s": null,
            "result": "---\nsource: invoice.pdf\n---\n# Title",
            "error": null,
        });
        let entry: DocumentEntry = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(entry.status, DocumentStatus::Ready);
        assert_eq!(entry.filename, "invoice.pdf");
        assert_eq!(entry.analyzer_id, "prebuilt-documentSearch");
        assert_eq!(entry.analysis_duration_s, Some(1.23));
        assert_eq!(entry.upload_duration_s, None);
        assert!(entry.result.is_some());
        // Python reads the same form.
        assert_eq!(serde_json::to_value(&entry).unwrap(), json);
    }

    #[test]
    fn test_failed_entry() {
        let json = json!({
            "status": "failed",
            "filename": "bad.pdf",
            "media_type": "application/pdf",
            "analyzer_id": "prebuilt-documentSearch",
            "analyzed_at": "2026-01-01T00:00:00+00:00",
            "analysis_duration_s": 0.5,
            "upload_duration_s": null,
            "result": null,
            "error": "Service unavailable",
        });
        let entry: DocumentEntry = serde_json::from_value(json).unwrap();
        assert_eq!(entry.status, DocumentStatus::Failed);
        assert_eq!(entry.error.as_deref(), Some("Service unavailable"));
        assert_eq!(entry.result, None);
    }
}

mod test_file_search_config {
    use agent_framework_contentunderstanding::FileSearch;
    use agent_framework_testkit::{FakeTransport, HttpReply};
    use serde_json::json;

    use crate::support::{FakeStore, search_tool};

    #[tokio::test]
    async fn test_required_fields() {
        let (store, tool) = (FakeStore::default(), search_tool());
        let config = FileSearch::new(store.clone(), "vs_123", tool.clone());
        assert_eq!(config.vector_store_id, "vs_123");
        assert!(config.tool.is_same(&tool));
        config.backend.delete_file("file").await.unwrap();
        assert_eq!(store.steps(), ["delete file"]);
    }

    #[tokio::test]
    async fn test_from_openai_factory() {
        let tool = search_tool();
        for (is_openai, purpose) in [(true, "user_data"), (false, "assistants")] {
            let service = FakeTransport::new().otherwise(HttpReply::json(&json!({"id": "file_1"})));
            let config = if is_openai {
                FileSearch::openai(service.clone(), "vs_abc", tool.clone())
            } else {
                FileSearch::foundry(service.clone(), "vs_abc", tool.clone())
            };
            assert_eq!(config.vector_store_id, "vs_abc");
            assert!(config.tool.is_same(&tool));
            config
                .backend
                .upload_file("vs_abc", "a.md", b"text")
                .await
                .unwrap();
            let body = String::from_utf8(service.sent()[0].body.to_vec()).unwrap();
            assert!(body.contains(&format!("\r\n\r\n{purpose}\r\n")), "{body}");
        }
    }
}
