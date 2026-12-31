//! Files in a store for search.

mod test_file_search_integration {
    use agent_framework_contentunderstanding::DocumentStatus;
    use agent_framework_core::Session;
    use agent_framework_core::Tool;
    use serde_json::{Value, json};

    use crate::support::{
        FakeStore, Store, before, document, entry, file, file_search, has_note, listed, message,
        milliseconds, notes, pdf, pdf_service, provider, restored, result, service, session_with,
        state, status, waiting_session,
    };

    #[tokio::test]
    async fn test_file_search_uploads_to_vector_store() {
        let store = FakeStore::default();
        let search = file_search(&store);
        let provider = provider(&pdf_service()).with_file_search(search.clone());
        let input = message("Analyze this", [pdf("doc.pdf")]);
        let turn = before(&provider, &Session::new(), input).await;
        let uploads = store.uploads();
        assert_eq!(uploads.len(), 1);
        assert_eq!(
            (uploads[0].0.as_str(), uploads[0].1.as_str()),
            ("vs_test123", "doc.pdf.md")
        );
        assert!(
            turn.tools
                .iter()
                .any(|tool: &Tool| tool.is_same(&search.tool))
        );
    }

    #[tokio::test]
    async fn test_file_search_no_content_injection() {
        let search = file_search(&FakeStore::default());
        let provider = provider(&pdf_service()).with_file_search(search);
        let input = message("Analyze this", [pdf("doc.pdf")]);
        let turn = before(&provider, &Session::new(), input).await;
        assert!(!has_note(&turn, "Contoso"), "{:?}", notes(&turn));
    }

    #[tokio::test]
    async fn test_cleanup_deletes_uploaded_files() {
        let store = FakeStore::default();
        let provider = provider(&pdf_service()).with_file_search(file_search(&store));
        let input = message("Analyze this", [pdf("doc.pdf")]);
        before(&provider, &Session::new(), input).await;
        provider.close().await;
        assert_eq!(store.steps(), ["index file_1", "delete file_1"]);
    }

    #[tokio::test]
    async fn test_no_file_search_injects_content() {
        let provider = provider(&pdf_service());
        let input = message("Analyze this", [pdf("doc.pdf")]);
        let turn = before(&provider, &Session::new(), input).await;
        assert!(has_note(&turn, "Contoso"));
    }

    #[tokio::test]
    async fn test_file_search_multiple_files() {
        let store = FakeStore::default();
        let service = service(vec![result("pdf"), result("audio")]);
        let provider = provider(&service).with_file_search(file_search(&store));
        let files = [
            pdf("doc.pdf"),
            file(b"\x00audio-fake", "audio/mp3", "call.mp3"),
        ];
        before(&provider, &Session::new(), message("Compare these", files)).await;
        assert_eq!(store.uploads().len(), 2);
    }

    #[tokio::test]
    async fn test_file_search_skips_empty_markdown() {
        let store = FakeStore::default();
        let service = service(vec![json!({"contents": [{"markdown": "", "fields": {}}]})]);
        let provider = provider(&service).with_file_search(file_search(&store));
        let input = message("Analyze this", [pdf("empty.pdf")]);
        before(&provider, &Session::new(), input).await;
        assert_eq!(store.uploads(), []);
    }

    #[tokio::test]
    async fn test_pending_resolution_uploads_to_vector_store() {
        let store = FakeStore::default();
        let provider = provider(&pdf_service()).with_file_search(file_search(&store));
        let session = waiting_session("report.pdf");
        let turn = before(&provider, &session, message("Is the report ready?", [])).await;
        assert_eq!(
            status(&provider, &session, "report.pdf"),
            DocumentStatus::Ready
        );
        assert_eq!(store.uploads().len(), 1);
        assert!(!has_note(&turn, "Contoso"));
        assert!(has_note(&turn, "file_search"));
        assert!(!has_note(&turn, "provided above"));
    }

    const TEXT: &str = "# Report\nDocument content";

    /// A session with a file that the service read, and that the store does not have.
    fn uploading_session(documents: impl Fn(&Value) -> Value) -> Session {
        let mut entry = entry("uploading", "report.pdf");
        entry["analyzed_at"] = "2026-01-01T00:00:00+00:00".into();
        entry["analysis_duration_s"] = 0.1.into();
        entry["result"] = TEXT.into();
        session_with(&json!({
            "documents": documents(&entry),
            "_pending_uploads": [["report.pdf", entry]],
        }))
    }

    fn known(entry: &Value) -> Value {
        json!({"report.pdf": entry})
    }

    fn upload() -> (String, String, String) {
        (
            "vs_test123".to_owned(),
            "report.pdf.md".to_owned(),
            TEXT.to_owned(),
        )
    }

    #[tokio::test]
    async fn test_pending_upload_updates_canonical_document() {
        for (is_restored, fails) in [(false, false), (false, true), (true, false), (true, true)] {
            let answers: &[Store] = if fails { &[Store::Fails] } else { &[] };
            let store = FakeStore::default().with_answers(answers, &[]);
            let provider = provider(&pdf_service()).with_file_search(file_search(&store));
            let mut session = uploading_session(known);
            if is_restored {
                session = restored(&session);
            }
            let turn = before(&provider, &session, message("Is the report ready?", [])).await;
            let document = document(&provider, &session, "report.pdf");
            let status = if fails {
                DocumentStatus::Failed
            } else {
                DocumentStatus::Ready
            };
            assert_eq!(document.status, status);
            assert!(document.upload_duration_s.is_some());
            let error = document.error.unwrap_or_default();
            assert_eq!(error.contains("upload unavailable"), fails, "{error}");
            assert_eq!(state(&session)["_pending_uploads"], json!([]));
            assert_eq!(store.uploads(), [upload()]);
            let list = listed(&turn).await;
            assert_eq!(list[0]["status"], json!(status));
            assert_eq!(
                list[0]["upload_duration_s"],
                json!(document.upload_duration_s)
            );
        }
    }

    #[tokio::test]
    async fn test_pending_upload_timeout_then_restore_and_success() {
        let store = FakeStore::default().with_answers(&[Store::IsSilent], &[]);
        let provider = provider(&pdf_service())
            .with_file_search(file_search(&store))
            .with_max_wait(milliseconds(10));
        let session = restored(&uploading_session(known));
        before(&provider, &session, message("Is the report ready?", [])).await;
        assert_eq!(
            state(&session)["_pending_uploads"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            status(&provider, &session, "report.pdf"),
            DocumentStatus::Uploading
        );
        let session = restored(&session);
        before(&provider, &session, Vec::new()).await;
        let document = document(&provider, &session, "report.pdf");
        assert_eq!(document.status, DocumentStatus::Ready);
        assert!(document.upload_duration_s.is_some());
        assert_eq!(document.error, None);
        assert_eq!(state(&session)["_pending_uploads"], json!([]));
        assert_eq!(store.uploads().len(), 2);
    }

    #[tokio::test]
    async fn test_pending_upload_without_document_keeps_existing_fallback() {
        let store = FakeStore::default();
        let provider = provider(&pdf_service()).with_file_search(file_search(&store));
        let session = restored(&uploading_session(|_| json!({})));
        before(&provider, &session, Vec::new()).await;
        let state = state(&session);
        assert_eq!(state["documents"], json!({}));
        assert_eq!(state["_pending_uploads"], json!([]));
        assert_eq!(store.uploads(), [upload()]);
    }
}
