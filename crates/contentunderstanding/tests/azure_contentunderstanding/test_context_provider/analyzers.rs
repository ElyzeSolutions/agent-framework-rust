//! Which analyzer reads a file.

mod test_analyzer_auto_detection {
    use agent_framework_testkit::FakeTransport;

    use crate::support::provider;

    fn check(media_types: &[&str], analyzer: &str) {
        let provider = provider(&FakeTransport::new());
        for media_type in media_types {
            assert_eq!(provider.analyzer_for(media_type), analyzer, "{media_type}");
        }
    }

    #[test]
    fn test_explicit_analyzer_always_wins() {
        let provider = provider(&FakeTransport::new()).with_analyzer("prebuilt-invoice");
        for media_type in ["audio/mp3", "video/mp4", "application/pdf"] {
            assert_eq!(provider.analyzer_for(media_type), "prebuilt-invoice");
        }
    }

    #[test]
    fn test_auto_detect_pdf() {
        check(&["application/pdf"], "prebuilt-documentSearch");
    }

    #[test]
    fn test_auto_detect_image() {
        check(&["image/jpeg", "image/png"], "prebuilt-documentSearch");
    }

    #[test]
    fn test_auto_detect_audio() {
        check(
            &["audio/mp3", "audio/wav", "audio/mpeg"],
            "prebuilt-audioSearch",
        );
    }

    #[test]
    fn test_auto_detect_video() {
        check(&["video/mp4", "video/webm"], "prebuilt-videoSearch");
    }

    #[test]
    fn test_auto_detect_unknown_falls_back_to_document() {
        check(&["application/octet-stream"], "prebuilt-documentSearch");
    }
}

mod test_analyzer_auto_detection_e2e {
    use agent_framework_contentunderstanding::ContentUnderstandingProvider;
    use agent_framework_core::Session;
    use agent_framework_core::types::Content;

    use crate::support::{before, document, file, message, pdf, provider, result, service};

    /// The analyzer in the state and in the request must be this one.
    async fn check(
        kind: &str,
        change: impl Fn(ContentUnderstandingProvider) -> ContentUnderstandingProvider,
        file: Content,
        analyzer: &str,
    ) {
        let service = service(vec![result(kind)]);
        let (provider, session) = (change(provider(&service)), Session::new());
        let name = file.additional_properties["filename"]
            .as_str()
            .unwrap()
            .to_owned();
        before(&provider, &session, message("Read this", [file])).await;
        assert_eq!(document(&provider, &session, &name).analyzer_id, analyzer);
        let path = &service.paths()[0];
        let start = format!("POST contentunderstanding/analyzers/{analyzer}:analyzeBinary?");
        assert!(path.starts_with(&start), "{path}");
    }

    #[tokio::test]
    async fn test_audio_file_uses_audio_analyzer() {
        let file = file(b"\x00audio", "audio/mp3", "call.mp3");
        check("audio", |provider| provider, file, "prebuilt-audioSearch").await;
    }

    #[tokio::test]
    async fn test_video_file_uses_video_analyzer() {
        let file = file(b"\x00video", "video/mp4", "demo.mp4");
        check("video", |provider| provider, file, "prebuilt-videoSearch").await;
    }

    #[tokio::test]
    async fn test_pdf_file_uses_document_analyzer() {
        let file = pdf("report.pdf");
        check("pdf", |provider| provider, file, "prebuilt-documentSearch").await;
    }

    #[tokio::test]
    async fn test_explicit_override_ignores_media_type() {
        let file = file(b"\x00audio", "audio/mp3", "call.mp3");
        let change =
            |provider: ContentUnderstandingProvider| provider.with_analyzer("prebuilt-invoice");
        check("audio", change, file, "prebuilt-invoice").await;
    }

    #[tokio::test]
    async fn test_per_file_analyzer_overrides_provider_default() {
        let file = pdf("invoice.pdf").with_property("analyzer_id", "prebuilt-invoice");
        let change = |provider: ContentUnderstandingProvider| {
            provider.with_analyzer("prebuilt-documentSearch")
        };
        check("pdf", change, file, "prebuilt-invoice").await;
    }
}
