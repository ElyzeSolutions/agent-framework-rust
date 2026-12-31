//! What a run does with the files of a person.

mod test_before_run_new_file {
    use agent_framework_contentunderstanding::DocumentStatus;
    use agent_framework_core::Session;
    use agent_framework_core::types::Content;

    use crate::support::{
        before, message, notes, pdf, pdf_service, provider, service, started, state, status,
    };

    #[tokio::test]
    async fn test_single_pdf_analyzed() {
        let service = pdf_service();
        let (provider, session) = (provider(&service), Session::new());
        let input = message("What's on this invoice?", [pdf("invoice.pdf")]);
        let turn = before(&provider, &session, input).await;
        assert_eq!(
            status(&provider, &session, "invoice.pdf"),
            DocumentStatus::Ready
        );
        let contents = turn.input.iter().flat_map(|message| &message.contents);
        assert!(
            contents
                .into_iter()
                .all(|content| content.media_type().is_none())
        );
        assert_ne!(notes(&turn), [""; 0]);
    }

    #[tokio::test]
    async fn test_url_input_analyzed() {
        let service = pdf_service();
        let (provider, session) = (provider(&service), Session::new());
        let url = "https://example.com/report.pdf";
        let file = Content::uri(url, Some("application/pdf")).unwrap();
        before(
            &provider,
            &session,
            message("Analyze this document", [file]),
        )
        .await;
        let sent = &service.paths()[0];
        assert!(sent.contains("prebuilt-documentSearch:analyze?"), "{sent}");
        assert_eq!(service.bodies()[0]["inputs"][0]["url"], url);
        assert_eq!(
            status(&provider, &session, "report.pdf"),
            DocumentStatus::Ready
        );
    }

    #[tokio::test]
    async fn test_text_only_skipped() {
        let service = service(Vec::new());
        let (provider, session) = (provider(&service), Session::new());
        before(&provider, &session, message("What's the weather?", [])).await;
        assert_eq!(started(&service), 0);
        assert!(state(&session).is_null());
    }
}

mod test_before_run_multi_file {
    use agent_framework_contentunderstanding::DocumentStatus;
    use agent_framework_core::Session;

    use crate::support::{before, file, message, pdf, provider, result, service, status};

    #[tokio::test]
    async fn test_two_files_both_analyzed() {
        let service = service(vec![result("pdf"), result("image")]);
        let (provider, session) = (provider(&service), Session::new());
        let files = [
            pdf("doc1.pdf"),
            file(b"\x89PNG fake", "image/png", "chart.png"),
        ];
        before(
            &provider,
            &session,
            message("Compare these documents", files),
        )
        .await;
        assert_eq!(provider.documents(&session).unwrap().len(), 2);
        for name in ["doc1.pdf", "chart.png"] {
            assert_eq!(status(&provider, &session, name), DocumentStatus::Ready);
        }
    }
}

mod test_before_run_timeout {
    use agent_framework_contentunderstanding::DocumentStatus;
    use agent_framework_core::Session;
    use agent_framework_testkit::HttpReply;

    use crate::support::{
        before, has_note, message, milliseconds, pdf, provider, service_with, state, status,
    };

    #[tokio::test]
    async fn test_exceeds_max_wait_defers_to_background() {
        let service = service_with(HttpReply::Silent);
        let provider = provider(&service).with_max_wait(milliseconds(100));
        let session = Session::new();
        let turn = before(
            &provider,
            &session,
            message("Analyze this", [pdf("big_doc.pdf")]),
        )
        .await;
        assert_eq!(
            status(&provider, &session, "big_doc.pdf"),
            DocumentStatus::Analyzing
        );
        let waiting = &state(&session)["_pending_tokens"]["big_doc.pdf"];
        assert_eq!(waiting["continuation_token"], "op0");
        assert_eq!(waiting["analyzer_id"], "prebuilt-documentSearch");
        assert!(has_note(&turn, "being analyzed"));
    }
}

mod test_before_run_pending_resolution {
    use agent_framework_contentunderstanding::DocumentStatus;
    use serde_json::json;

    use crate::support::{
        before, document, message, pdf_service, provider, state, waiting_session,
    };

    #[tokio::test]
    async fn test_pending_completes_on_next_turn() {
        let (provider, session) = (provider(&pdf_service()), waiting_session("report.pdf"));
        before(&provider, &session, message("Is the report ready?", [])).await;
        let document = document(&provider, &session, "report.pdf");
        assert_eq!(document.status, DocumentStatus::Ready);
        assert!(document.result.is_some());
        assert_eq!(state(&session)["_pending_tokens"], json!({}));
    }
}

mod test_before_run_pending_failure {
    use agent_framework_contentunderstanding::DocumentStatus;
    use agent_framework_testkit::HttpReply;
    use http::StatusCode;

    use crate::support::{before, document, message, provider, service_with, waiting_session};

    #[tokio::test]
    async fn test_pending_task_failure_updates_state() {
        let body = r#"{"error": {"code": "Gone", "message": "CU service unavailable"}}"#;
        let service = service_with(HttpReply::status(StatusCode::NOT_FOUND, body));
        let (provider, session) = (provider(&service), waiting_session("bad_doc.pdf"));
        before(&provider, &session, message("Check status", [])).await;
        let document = document(&provider, &session, "bad_doc.pdf");
        assert_eq!(document.status, DocumentStatus::Failed);
        assert!(document.error.unwrap().contains("CU service unavailable"));
    }
}

mod test_error_handling {
    use agent_framework_contentunderstanding::DocumentStatus;
    use agent_framework_core::Session;
    use agent_framework_testkit::HttpReply;
    use serde_json::json;

    use crate::support::{before, document, message, pdf, provider, service_with};

    #[tokio::test]
    async fn test_cu_service_error() {
        let failed = json!({"status": "Failed", "error": {"message": "Service unavailable"}});
        let service = service_with(HttpReply::json(&failed));
        let (provider, session) = (provider(&service), Session::new());
        before(
            &provider,
            &session,
            message("Analyze this", [pdf("error.pdf")]),
        )
        .await;
        let document = document(&provider, &session, "error.pdf");
        assert_eq!(document.status, DocumentStatus::Failed);
        assert!(document.error.unwrap().contains("Service unavailable"));
    }
}

mod test_binary_stripping {
    use agent_framework_core::Session;
    use agent_framework_core::types::Message;

    use crate::support::{before, file, message, pdf, pdf_service, provider, service};

    #[tokio::test]
    async fn test_supported_files_stripped() {
        let provider = provider(&pdf_service());
        let input = message("What's in here?", [pdf("doc.pdf")]);
        let turn = before(&provider, &Session::new(), input).await;
        assert_eq!(turn.input[0].contents.len(), 1);
        let texts: Vec<_> = turn.input.iter().map(Message::text).collect();
        assert_eq!(texts, ["What's in here?"]);
    }

    #[tokio::test]
    async fn test_unsupported_files_left_in_place() {
        let provider = provider(&service(Vec::new()));
        let zip = file(b"PK\x03\x04fake", "application/zip", "archive.zip");
        let input = message("What's in this zip?", [zip]);
        let turn = before(&provider, &Session::new(), input).await;
        let left = &turn.input[0].contents[1];
        assert_eq!(left.media_type(), Some("application/zip"));
    }
}

mod test_content_range_support {
    use agent_framework_core::Session;
    use agent_framework_core::types::Content;

    use crate::support::{before, message, pdf_service, provider};

    #[tokio::test]
    async fn test_content_range_passed_to_begin_analyze() {
        let service = pdf_service();
        let url = "https://example.com/report.pdf";
        let file = Content::uri(url, Some("application/pdf")).unwrap();
        let file = file
            .with_property("filename", "report.pdf")
            .with_property("content_range", "1-3");
        let input = message("Analyze pages 1-3", [file]);
        before(&provider(&service), &Session::new(), input).await;
        let body = &service.bodies()[0];
        assert_eq!(body["inputs"].as_array().unwrap().len(), 1);
        assert_eq!(body["inputs"][0]["range"], "1-3");
        assert_eq!(body["inputs"][0]["url"], url);
    }
}
