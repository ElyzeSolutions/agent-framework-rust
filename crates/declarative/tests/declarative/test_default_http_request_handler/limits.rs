mod test_response_body_limits {
    use std::num::NonZeroUsize;
    use std::sync::Arc;

    use agent_framework_core::types::{Error, ErrorKind};
    use agent_framework_declarative::{
        DefaultHttpRequestHandler, HttpRequestHandler as _, HttpRequestInfo, HttpRequestResult,
    };
    use agent_framework_testkit::in_time;
    use flate2::Compression;
    use reqwest::header::{ACCEPT_ENCODING, HeaderMap, HeaderValue};
    use reqwest::redirect::Policy;

    use super::super::encodings::{encoded, gzip, gzip_with, zlib};
    use super::super::{URL, choosing, fails, send};
    use crate::support::http::{Parts, Web, get, pairs, streamed};
    use crate::support::site::{Reply, Site};

    /// Asks a server with one answer. The body must be closed after it.
    async fn ask(
        request: HttpRequestInfo,
        status: u16,
        encoding: &str,
        parts: Parts,
        limit: Option<usize>,
    ) -> Result<HttpRequestResult, Error> {
        let (encoding, body) = (encoding.to_owned(), parts.clone());
        let web =
            Web::new(move |_| streamed(status, &[("Content-Encoding", encoding.as_str())], &body));
        let mut handler = web.handler();
        if let Some(limit) = limit {
            handler = handler.max_response_body_bytes(NonZeroUsize::new(limit).unwrap());
        }
        let answer = in_time(handler.send(request)).await;
        assert!(parts.is_closed());
        answer
    }

    #[track_caller]
    fn is_too_long(answer: Result<HttpRequestResult, Error>) {
        let error = answer.expect_err("the body is too long").to_string();
        let text = "The HTTP response body exceeds the configured limit";
        assert_eq!(error, text);
    }

    #[tokio::test]
    async fn test_large_response_body_limit_accepts_small_encoded_body() {
        for limit in [usize::MAX, usize::MAX - 1] {
            for encoding in ["gzip", "deflate"] {
                let parts = Parts::new(vec![encoded(encoding, b"ok")]);
                let answer = ask(get(URL), 200, encoding, parts, Some(limit)).await;
                assert_eq!(answer.unwrap().body, "ok");
            }
        }
    }

    #[tokio::test]
    async fn test_selected_client_encoding_policy_is_preserved() {
        let site = Site::start(|_| Some(Reply::new(200, &[], "ok"))).await;
        for (of_client, of_request, expected) in [
            ("identity", None, "identity"),
            ("deflate;q=0.5", None, "deflate;q=0.5"),
            ("identity", Some("gzip"), "gzip"),
        ] {
            let policy = HeaderValue::from_static(of_client);
            let client = reqwest::Client::builder()
                .default_headers(HeaderMap::from_iter([(ACCEPT_ENCODING, policy)]))
                .build()
                .unwrap();
            for is_chosen in [false, true] {
                let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
                let handler = if is_chosen {
                    choosing(handler, Some(Arc::new(client.clone()))).0
                } else {
                    handler.client(client.clone())
                };
                let mut request = get(&site.url);
                let own = of_request.map(|one| ("Accept-Encoding", one));
                request.headers = pairs(own.as_slice());
                assert_eq!(send(&handler, request).await.body, "ok");
                let last = site.got().pop().unwrap();
                assert_eq!(last.header("accept-encoding"), Some(expected));
            }
        }
    }

    #[tokio::test]
    async fn test_response_body_above_default_limit_is_rejected() {
        let body = vec![b'a'; 10 * 1024 * 1024 + 1];
        for encoding in ["identity", "gzip", "gzip, gzip"] {
            let parts = Parts::new(vec![encoded(encoding, &body)]);
            is_too_long(ask(get(URL), 200, encoding, parts, None).await);
        }
    }

    #[tokio::test]
    async fn test_configured_limit_counts_decoded_bytes() {
        for encoding in ["identity", "gzip", "gzip, gzip", "deflate", "raw-deflate"] {
            for size in [127, 128, 129] {
                let body = "a".repeat(size);
                let parts = Parts::bytes(&encoded(encoding, body.as_bytes()));
                let name = encoding.replace("raw-", "");
                let answer = ask(get(URL), 200, &name, parts, Some(128)).await;
                if size > 128 {
                    is_too_long(answer);
                } else {
                    assert_eq!(answer.unwrap().body, body, "{encoding}");
                }
            }
        }
    }

    #[tokio::test]
    async fn test_wire_limit_stops_before_next_chunk() {
        let parts = Parts::new(vec![vec![b'a'; 129], b"unused".to_vec()]);
        is_too_long(ask(get(URL), 200, "identity", parts.clone(), Some(128)).await);
        assert_eq!(parts.reads(), 1);
    }

    #[tokio::test]
    async fn test_intermediate_decoding_stage_is_limited() {
        let inner = gzip_with(&[b'a'; 64], Compression::none());
        let parts = Parts::new(vec![gzip(&inner)]);
        is_too_long(ask(get(URL), 200, "gzip, gzip", parts, Some(64)).await);
    }

    /// Here it is the client that follows, so the test uses a real one.
    #[tokio::test]
    async fn test_redirect_limit_and_cross_host_headers_are_preserved() {
        let other = Site::start(|_| {
            let next = [("Location", "/again")];
            Some(Reply::new(307, &next, "ok"))
        })
        .await;
        let next = format!("{}/next", other.url);
        let site =
            Site::start(move |_| Some(Reply::new(307, &[("Location", next.as_str())], "ok"))).await;
        let client = reqwest::Client::builder().redirect(Policy::limited(1));
        let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
        let handler = handler.client(client.build().unwrap());
        let mut request = get(&site.url);
        request.headers = pairs(&[("Authorization", "Basic abc")]);
        fails(&handler, request).await;
        assert_eq!(site.got()[0].header("authorization"), Some("Basic abc"));
        assert_eq!(other.paths(), ["/next"]);
        assert_eq!(other.got()[0].header("authorization"), None);
    }

    #[tokio::test]
    async fn test_cancellation_closes_pending_response() {
        let parts = Parts::pending();
        let body = parts.clone();
        let handler = Web::new(move |_| streamed(200, &[], &body)).handler();
        let task = tokio::spawn(async move { handler.send(get(URL)).await });
        let started = async {
            while parts.reads() == 0 {
                tokio::task::yield_now().await;
            }
        };
        in_time(started).await;
        task.abort();
        assert!(in_time(task).await.unwrap_err().is_cancelled());
        assert!(parts.is_closed());
    }

    #[tokio::test]
    async fn test_empty_bodyless_response_does_not_require_encoded_body() {
        for (method, status) in [
            ("HEAD", 200),
            ("GET", 100),
            ("GET", 101),
            ("GET", 199),
            ("GET", 204),
            ("GET", 205),
            ("GET", 304),
            ("CONNECT", 200),
            ("CONNECT", 299),
        ] {
            let request = HttpRequestInfo::new(method, URL);
            let answer = ask(request, status, "gzip", Parts::default(), None).await;
            assert_eq!(answer.unwrap().body, "", "{method} {status}");
        }
    }

    #[tokio::test]
    async fn test_empty_encoded_response_with_body_is_rejected() {
        for encoding in ["gzip", "deflate"] {
            for (method, status) in [("GET", 200), ("CONNECT", 300)] {
                let request = HttpRequestInfo::new(method, URL);
                let answer = ask(request, status, encoding, Parts::default(), None).await;
                let error = answer.unwrap_err().to_string();
                assert!(error.contains("Incomplete"), "{error}");
            }
        }
    }

    /// The first bytes are a right header of zlib, but the body is one without a header.
    #[tokio::test]
    async fn test_raw_deflate_with_wrapped_header_prefix_is_decoded() {
        let body = [
            &[0x78, 0x9c, 0x00, 0x63, 0xff][..],
            &[b'a'; 156],
            &[0x01, 0x00, 0x00, 0xff, 0xff],
        ];
        let body = body.concat();
        for size in [1, 166] {
            let parts = Parts::new(body.chunks(size).map(<[u8]>::to_vec).collect());
            let answer = ask(get(URL), 200, "deflate", parts, Some(256)).await;
            assert_eq!(answer.unwrap().body, "a".repeat(156));
        }
    }

    #[tokio::test]
    async fn test_mixed_encoding_finalization_preserves_limit() {
        for encoding in ["gzip, deflate", "deflate, gzip", "deflate, deflate"] {
            for size in [128, 129] {
                let body = "a".repeat(size);
                let parts = Parts::bytes(&encoded(encoding, body.as_bytes()));
                let answer = ask(get(URL), 200, encoding, parts, Some(128)).await;
                if size > 128 {
                    is_too_long(answer);
                } else {
                    assert_eq!(answer.unwrap().body, body, "{encoding}");
                }
            }
        }
    }

    #[tokio::test]
    async fn test_invalid_content_encoding_closes_response() {
        let mut short_gzip = gzip(b"body");
        short_gzip.pop();
        let mut short_zlib = zlib(b"body");
        short_zlib.pop();
        let long_gzip = [gzip(b"body"), b"extra".to_vec()].concat();
        for (encoding, body) in [
            ("br", b"body".to_vec()),
            ("gzip", b"invalid".to_vec()),
            ("gzip", short_gzip),
            ("deflate", short_zlib),
            ("gzip", long_gzip),
            ("gzip, gzip, gzip, gzip, gzip", b"body".to_vec()),
        ] {
            let answer = ask(get(URL), 200, encoding, Parts::new(vec![body]), None).await;
            let error = answer.expect_err(encoding);
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
        }
    }
}
