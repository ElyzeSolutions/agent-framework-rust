//! Parameters of a `data:` address, and the media type of bytes.

use agent_framework_types::{Content, ErrorKind, detect_media_type, detect_media_type_of_base64};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

mod test_data_uri_parameters {
    use super::*;

    fn media_type(uri: &str) -> String {
        let content = Content::uri(uri, None).unwrap();
        assert_eq!(content.type_name(), "data");
        assert_eq!(content.as_media().unwrap().uri, uri);
        content.media_type().unwrap().to_owned()
    }

    #[test]
    fn test_charset_parameter_accepted() {
        assert_eq!(
            media_type("data:text/plain;charset=utf-8,hello%20world"),
            "text/plain"
        );
    }

    #[test]
    fn test_media_type_extracted_without_parameters() {
        assert_eq!(media_type("data:text/plain,hello"), "text/plain");
    }

    #[test]
    fn test_empty_media_type_defaults_to_text_plain() {
        assert_eq!(media_type("data:;base64,aGVsbG8="), "text/plain");
    }

    #[test]
    fn test_charset_and_base64_accepted() {
        assert_eq!(
            media_type("data:application/json;charset=utf-8;base64,e30="),
            "application/json"
        );
    }

    #[test]
    fn test_base64_must_be_last_parameter() {
        for uri in [
            "data:image/png;base64;charset=utf-8,aGk=",
            "data:image/png;base64;base64,aGk=",
        ] {
            let error = Content::uri(uri, None).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Content);
            assert!(
                error.message().contains("must be the last parameter"),
                "{error}"
            );
        }
    }

    #[test]
    fn test_base64_as_last_parameter_accepted() {
        assert_eq!(
            media_type("data:image/png;charset=utf-8;base64,aGk="),
            "image/png"
        );
    }

    #[test]
    fn test_unknown_bare_encoding_still_rejected() {
        let error = Content::uri("data:text/plain;gzip,hello", None).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Content);
        assert!(
            error.message().contains("Unsupported data URI encoding"),
            "{error}"
        );
    }

    #[test]
    fn test_explicit_media_type_wins_over_uri() {
        let content =
            Content::uri("data:text/plain;charset=utf-8,hello", Some("text/csv")).unwrap();
        assert_eq!(content.media_type(), Some("text/csv"));
    }
}

mod test_media_type_detection {
    use super::*;

    fn detect(parts: &[&[u8]]) -> Option<&'static str> {
        detect_media_type(&parts.concat())
    }

    #[test]
    fn test_plain_text_starting_with_bm_is_not_bmp() {
        assert_eq!(detect(&[b"BMW is a car"]), None);
    }

    #[test]
    fn test_real_bmp_header_detected() {
        for size in [12_u32, 40, 52, 56, 64, 108, 124] {
            let header = vec![0; size.try_into().unwrap()];
            assert_eq!(
                detect(&[b"BM", &[0; 12], &size.to_le_bytes(), &header]),
                Some("image/bmp"),
                "{size}"
            );
        }
    }

    #[test]
    fn test_xml_document_is_not_svg() {
        assert_eq!(detect(&[b"<?xml version='1.0'?><rss/>"]), None);
    }

    #[test]
    fn test_svg_with_xml_prolog_detected() {
        let svg = b"<?xml version='1.0'?><svg xmlns='http://www.w3.org/2000/svg'></svg>";
        assert_eq!(detect(&[svg]), Some("image/svg+xml"));
    }

    #[test]
    fn test_bare_svg_element_detected() {
        assert_eq!(detect(&[b"<svg></svg>"]), Some("image/svg+xml"));
    }

    #[test]
    fn test_svg_with_leading_whitespace_or_bom_detected() {
        for prefix in [b"  \n".as_slice(), b"\xef\xbb\xbf", b" \xef\xbb\xbf\n"] {
            assert_eq!(
                detect(&[prefix, b"<svg/>"]),
                Some("image/svg+xml"),
                "{prefix:?}"
            );
        }
    }

    #[test]
    fn test_svg_named_prefix_is_not_svg() {
        for prefix in [b"".as_slice(), b"<?xml version='1.0'?>"] {
            assert_eq!(detect(&[prefix, b"<svgish/>"]), None);
        }
    }

    #[test]
    fn test_mpeg2_layer3_frame_sync_detected() {
        assert_eq!(detect(&[b"\xff\xf2\x90\x00", &[0; 20]]), Some("audio/mpeg"));
    }

    #[test]
    fn test_mpeg25_layer3_frame_sync_detected() {
        assert_eq!(detect(&[b"\xff\xe3\x90\x00", &[0; 20]]), Some("audio/mpeg"));
    }

    #[test]
    fn test_reserved_layer_not_mpeg() {
        assert_eq!(detect(&[b"\xff\xf9\x90\x00", &[0; 20]]), None);
    }

    #[test]
    fn test_reserved_version_not_mpeg() {
        assert_eq!(detect(&[b"\xff\xeb\x90\x00", &[0; 20]]), None);
    }

    #[test]
    fn test_invalid_base64_characters_rejected() {
        let error = detect_media_type_of_base64("iVBO!!!!Rw0KGgowMDAwMDAwMA==").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert_eq!(error.message(), "Invalid base64 data provided.");
    }

    #[test]
    fn test_valid_signatures_unchanged() {
        let filled = |start: &[u8]| detect(&[start, b"xxxxxxxx"]);
        assert_eq!(filled(b"\x89PNG\r\n\x1a\n"), Some("image/png"));
        assert_eq!(filled(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
        assert_eq!(filled(b"GIF89a"), Some("image/gif"));
        assert_eq!(detect(&[b"RIFF\0\0\0\0WEBP"]), Some("image/webp"));
        assert_eq!(detect(&[b"RIFF\0\0\0\0WAVE"]), Some("audio/wav"));
        assert_eq!(filled(b"ID3\x04\0"), Some("audio/mpeg"));
        assert_eq!(filled(b"OggS"), Some("audio/ogg"));
        assert_eq!(filled(b"fLaC"), Some("audio/flac"));
        assert_eq!(detect(&[b"%PDF-1.7"]), Some("application/pdf"));
        let png = STANDARD.encode(b"\x89PNG\r\n\x1a\nxxxxxxxx");
        assert_eq!(
            detect_media_type_of_base64(&png).unwrap(),
            Some("image/png")
        );
    }
}
