//! What a session remembers.

mod test_session_state {
    use agent_framework_contentunderstanding::DocumentStatus;
    use agent_framework_core::Session;

    use crate::support::{before, message, pdf, pdf_service, provider, status};

    #[tokio::test]
    async fn test_documents_persist_across_turns() {
        let (provider, session) = (provider(&pdf_service()), Session::new());
        before(
            &provider,
            &session,
            message("Analyze this", [pdf("doc.pdf")]),
        )
        .await;
        before(&provider, &session, message("What's the total?", [])).await;
        assert_eq!(
            status(&provider, &session, "doc.pdf"),
            DocumentStatus::Ready
        );
    }
}

mod test_list_documents_tool {
    use agent_framework_core::Session;

    use crate::support::{before, listed, message, pdf, pdf_service, provider};

    #[tokio::test]
    async fn test_returns_all_docs_with_status() {
        let provider = provider(&pdf_service());
        let input = message("Analyze this", [pdf("test.pdf")]);
        let turn = before(&provider, &Session::new(), input).await;
        let list = listed(&turn).await;
        assert_eq!(list.as_array().unwrap().len(), 1);
        assert_eq!(list[0]["name"], "test.pdf");
        assert_eq!(list[0]["status"], "ready");
    }
}

mod test_duplicate_document_key {
    use agent_framework_contentunderstanding::DocumentStatus;
    use agent_framework_core::Session;

    use crate::support::{
        before, file, has_note, message, pdf, pdf_service, provider, started, status,
    };

    #[tokio::test]
    async fn test_duplicate_filename_rejected() {
        let service = pdf_service();
        let (provider, session) = (provider(&service), Session::new());
        before(
            &provider,
            &session,
            message("Analyze this", [pdf("invoice.pdf")]),
        )
        .await;
        assert_eq!(
            status(&provider, &session, "invoice.pdf"),
            DocumentStatus::Ready
        );
        let other = file(b"different-content", "application/pdf", "invoice.pdf");
        let turn = before(&provider, &session, message("Analyze this too", [other])).await;
        assert_eq!(started(&service), 1);
        assert!(has_note(&turn, "already uploaded"));
    }

    #[tokio::test]
    async fn test_duplicate_in_same_turn_rejected() {
        let service = pdf_service();
        let (provider, session) = (provider(&service), Session::new());
        let other = file(b"other-content", "application/pdf", "report.pdf");
        let input = message("Analyze both", [pdf("report.pdf"), other]);
        let turn = before(&provider, &session, input).await;
        assert_eq!(started(&service), 1);
        assert_eq!(
            status(&provider, &session, "report.pdf"),
            DocumentStatus::Ready
        );
        assert!(has_note(&turn, "already uploaded"));
    }
}

mod test_session_isolation {
    use agent_framework_contentunderstanding::DocumentStatus;
    use agent_framework_core::Session;
    use agent_framework_testkit::HttpReply;

    use crate::support::{
        before, has_note, message, milliseconds, pdf, pdf_service, provider, service_with, state,
        status, waiting_session,
    };

    #[tokio::test]
    async fn test_background_task_isolated_per_session() {
        let service = service_with(HttpReply::Silent);
        let provider = provider(&service).with_max_wait(milliseconds(100));
        let (one, two) = (Session::new(), Session::new());
        before(
            &provider,
            &one,
            message("Analyze this", [pdf("report.pdf")]),
        )
        .await;
        assert!(state(&one)["_pending_tokens"]["report.pdf"].is_object());
        before(&provider, &two, message("Hello", [])).await;
        assert!(state(&two).is_null());
    }

    #[tokio::test]
    async fn test_completed_task_resolves_in_correct_session() {
        let provider = provider(&pdf_service());
        let (one, two) = (waiting_session("report.pdf"), Session::new());
        before(&provider, &one, message("Is it ready?", [])).await;
        assert_eq!(status(&provider, &one, "report.pdf"), DocumentStatus::Ready);
        let turn = before(&provider, &two, message("Hello", [])).await;
        assert_eq!(provider.documents(&two).unwrap().len(), 0);
        assert!(!has_note(&turn, "report.pdf"));
    }
}
