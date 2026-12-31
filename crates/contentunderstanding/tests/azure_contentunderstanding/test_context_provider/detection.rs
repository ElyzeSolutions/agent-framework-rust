//! Which files the provider takes.

mod test_document_key_derivation {
    use agent_framework_contentunderstanding::document_key;
    use agent_framework_core::types::Content;

    use crate::support::{PDF, pdf};

    #[test]
    fn test_filename_from_additional_properties() {
        assert_eq!(document_key(&pdf("my_report.pdf")), "my_report.pdf");
    }

    #[test]
    fn test_url_basename() {
        let url = "https://example.com/docs/annual_report.pdf";
        let content = Content::uri(url, Some("application/pdf")).unwrap();
        assert_eq!(document_key(&content), "annual_report.pdf");
    }

    #[test]
    fn test_content_hash_fallback() {
        let key = document_key(&Content::data(PDF, "application/pdf"));
        assert!(key.starts_with("doc_"), "{key}");
        assert_eq!(key.len(), 12);
    }
}

mod test_mime_sniffing {
    use agent_framework_core::Session;

    use crate::support::{
        before, document, file, message, pdf, pdf_service, provider, service, started,
    };

    const NOTHING: &str = "application/octet-stream";

    /// A file with this start and many zeros.
    fn long(start: &[u8]) -> Vec<u8> {
        [start, &[0; 250]].concat()
    }

    /// The media type and the analyzer after a run with this file.
    async fn read(start: &[u8], media_type: &str, name: &str) -> (String, String) {
        let service = pdf_service();
        let (provider, session) = (provider(&service), Session::new());
        let input = message("Read this", [file(&long(start), media_type, name)]);
        let turn = before(&provider, &session, input).await;
        assert_eq!(turn.input[0].contents.len(), 1, "the file must be gone");
        assert_eq!(started(&service), 1);
        let document = document(&provider, &session, name);
        (document.media_type, document.analyzer_id)
    }

    const MP4: &[u8] = b"\x00\x00\x00\x1cftypisom";

    #[tokio::test]
    async fn test_octet_stream_mp4_detected_and_stripped() {
        assert_eq!(read(MP4, NOTHING, "video.mp4").await.0, "video/mp4");
    }

    #[tokio::test]
    async fn test_octet_stream_wav_detected_via_sniff() {
        let start = b"RIFF\x00\x00\x00\x00WAVE";
        assert_eq!(read(start, NOTHING, "audio.wav").await.0, "audio/wav");
    }

    #[tokio::test]
    async fn test_octet_stream_mp3_detected_via_sniff() {
        assert_eq!(
            read(b"ID3\x04\x00\x00", NOTHING, "song.mp3").await.0,
            "audio/mpeg"
        );
    }

    #[tokio::test]
    async fn test_octet_stream_flac_alias_normalized() {
        assert_eq!(
            read(b"fLaC\x00\x00\x00\x00", NOTHING, "music.flac").await.0,
            "audio/flac"
        );
    }

    #[tokio::test]
    async fn test_octet_stream_unknown_binary_not_stripped() {
        let service = service(Vec::new());
        let unknown = long(b"\x00\x01\x02\x03random garbage");
        let input = message("What is this?", [file(&unknown, NOTHING, "mystery.bin")]);
        let turn = before(&provider(&service), &Session::new(), input).await;
        assert_eq!(turn.input[0].contents[1].media_type(), Some(NOTHING));
        assert_eq!(started(&service), 0);
    }

    #[tokio::test]
    async fn test_missing_mime_falls_back_to_filename() {
        assert_eq!(read(b"\x00", "", "recording.mp4").await.0, "video/mp4");
    }

    #[tokio::test]
    async fn test_correct_mime_not_sniffed() {
        let (provider, session) = (provider(&pdf_service()), Session::new());
        before(&provider, &session, message("Analyze", [pdf("doc.pdf")])).await;
        let document = document(&provider, &session, "doc.pdf");
        assert_eq!(document.media_type, "application/pdf");
        // The bytes say something else, and nobody looks at them.
        assert_eq!(
            read(MP4, "application/pdf", "doc.pdf").await.0,
            "application/pdf"
        );
    }

    #[tokio::test]
    async fn test_sniffed_video_uses_correct_analyzer() {
        assert_eq!(
            read(MP4, NOTHING, "demo.mp4").await.1,
            "prebuilt-videoSearch"
        );
    }
}

mod test_supported_media_types {
    use agent_framework_contentunderstanding::MediaTypes;

    #[test]
    fn test_pdf_supported() {
        assert!(MediaTypes::contains("application/pdf"));
    }

    #[test]
    fn test_audio_supported() {
        assert!(MediaTypes::contains("audio/mp3"));
        assert!(MediaTypes::contains("audio/wav"));
    }

    #[test]
    fn test_video_supported() {
        assert!(MediaTypes::contains("video/mp4"));
    }

    #[test]
    fn test_zip_not_supported() {
        assert!(!MediaTypes::contains("application/zip"));
    }
}
