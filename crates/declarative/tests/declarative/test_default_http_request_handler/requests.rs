mod test_request_composition {
    use http::Uri;

    use super::super::{URL, choosing, send};
    use crate::support::http::{Web, answer, get, pairs};

    /// Sends the parameters after the address and gives the target of the request.
    async fn target(url: &str, query: &[(&str, &str)]) -> String {
        let web = Web::ok();
        let mut request = get(url);
        request.query_parameters = pairs(query);
        send(&web.handler(), request).await;
        web.target()
    }

    #[tokio::test]
    async fn test_query_parameters_merged_into_url() {
        let target = target(URL, &[("q", "alpha"), ("limit", "5")]).await;
        assert_eq!(target, "/items?q=alpha&limit=5");
    }

    #[tokio::test]
    async fn test_query_parameters_preserve_url_query_string() {
        let url = "https://api.example.test/items?api-version=2025-01-01&tenant=alpha";
        let target = target(url, &[("page", "2")]).await;
        assert_eq!(target, "/items?api-version=2025-01-01&tenant=alpha&page=2");
    }

    /// The part after `#` never goes to a server. The function that chooses a client sees it.
    #[tokio::test]
    async fn test_query_parameters_append_before_fragment() {
        let web = Web::ok();
        let (handler, seen) = choosing(web.handler(), None);
        let mut request = get("https://api.example.test/items?api-version=2025-01-01#section");
        request.query_parameters = pairs(&[("page", "2")]);
        send(&handler, request).await;
        assert_eq!(web.target(), "/items?api-version=2025-01-01&page=2");
        let url = seen.lock().unwrap()[0].url.clone();
        assert!(url.ends_with("page=2#section"), "{url}");
    }

    #[tokio::test]
    async fn test_query_parameters_when_url_ends_with_question_mark() {
        let web = Web::ok();
        let mut request = get("https://api.example.test/items?");
        request.query_parameters = pairs(&[("page", "2")]);
        send(&web.handler(), request).await;
        let expected = Uri::from_static("https://api.example.test/items?page=2");
        assert_eq!(web.one().uri(), &expected);
    }

    /// A client of reqwest has no parameters of its own. Both values of the definition stay.
    #[tokio::test]
    async fn test_query_parameters_higher_precedence_than_client_params() {
        let url = "https://api.example.test/items?key=urlval";
        let target = target(url, &[("key", "qpval")]).await;
        assert_eq!(target, "/items?key=urlval&key=qpval");
    }

    #[tokio::test]
    async fn test_query_parameters_empty_key_skipped() {
        let target = target(URL, &[("", "shouldbedropped"), ("page", "2")]).await;
        assert_eq!(target, "/items?page=2");
    }

    /// Sends a body and gives the type and the body that went out.
    async fn sent(headers: &[(&str, &str)], body: &str, kind: Option<&str>) -> (String, Vec<u8>) {
        let web = Web::new(|_| answer(204, &[], ""));
        let mut request = get(URL);
        request.method = "POST".to_owned();
        request.headers = pairs(headers);
        request.body = Some(body.to_owned());
        request.body_content_type = kind.map(str::to_owned);
        send(&web.handler(), request).await;
        let sent = web.one();
        let kinds: Vec<_> = sent.headers().get_all("content-type").iter().collect();
        assert_eq!(kinds.len(), 1);
        (kinds[0].to_str().unwrap().to_owned(), sent.body().to_vec())
    }

    #[tokio::test]
    async fn test_body_content_type_forwarded() {
        let (kind, body) = sent(&[], r#"{"k":"v"}"#, Some("application/json")).await;
        assert_eq!(kind, "application/json");
        assert_eq!(body, br#"{"k":"v"}"#);
    }

    #[tokio::test]
    async fn test_existing_content_type_header_not_overwritten() {
        let own = [("Content-Type", "application/xml")];
        let (kind, _) = sent(&own, "<x/>", Some("application/json")).await;
        assert_eq!(kind, "application/xml");
    }

    #[tokio::test]
    async fn test_body_without_content_type_defaults_to_text_plain() {
        let (kind, body) = sent(&[], "hello", None).await;
        assert_eq!(kind, "text/plain");
        assert_eq!(body, b"hello");
    }
}

mod test_timeout {
    use std::time::Duration;

    use agent_framework_core::types::ErrorKind;
    use agent_framework_transport::{TransportError, TransportErrorKind};

    use super::super::{URL, fails};
    use crate::support::http::{Parts, Web, get, streamed};

    #[tokio::test]
    async fn test_per_request_timeout_surfaces_as_timeout_exception() {
        let slow = Web::trying(|_| Err(TransportError::new(TransportErrorKind::TimedOut, "slow")));
        // The head comes, and the body never does.
        let silent = Web::new(|_| streamed(200, &[], &Parts::pending()));
        for web in [slow, silent] {
            let mut request = get(URL);
            request.timeout = Some(Duration::from_millis(50));
            let error = fails(&web.handler(), request).await;
            assert_eq!(error.kind(), ErrorKind::TimedOut);
        }
    }
}

mod test_response_headers {
    use super::super::{URL, send};
    use crate::support::http::{Web, answer, get};

    #[tokio::test]
    async fn test_multi_value_headers_preserved() {
        let headers = [
            ("Content-Type", "application/json"),
            ("Set-Cookie", "a=1"),
            ("Set-Cookie", "b=2"),
        ];
        let web = Web::new(move |_| answer(200, &headers, "ok"));
        let answer = send(&web.handler(), get(URL)).await;
        assert!(answer.is_success());
        let values = |name| {
            let all = answer.headers.iter().filter(move |(one, _)| one == name);
            all.map(|(_, value)| value.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(values("set-cookie"), ["a=1", "b=2"]);
        assert_eq!(values("content-type"), ["application/json"]);
    }
}

mod test_validation {
    use agent_framework_core::types::ErrorKind;
    use agent_framework_declarative::DefaultHttpRequestHandler;

    use super::super::{choosing, fails};
    use crate::support::http::{Web, get};

    #[tokio::test]
    async fn test_invalid_url_rejected_before_client_selection() {
        for url in [
            "/items",
            "//api.example.test/items",
            "https:///items",
            "ftp://api.example.test/items",
            "https://api.example.test:invalid/items",
            "https://api.example.test/items\n",
        ] {
            let web = Web::ok();
            let (handler, seen) = choosing(web.handler(), None);
            let error = fails(&handler, get(url)).await;
            assert_eq!(error.kind(), ErrorKind::InvalidValue, "{url}");
            assert_eq!(seen.lock().unwrap().len() + web.got().len(), 0);
        }
    }

    #[tokio::test]
    async fn test_empty_url_raises() {
        let handler = DefaultHttpRequestHandler::to_any_server();
        let error = fails(&handler, get("")).await;
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }

    #[tokio::test]
    async fn test_empty_method_raises() {
        let handler = DefaultHttpRequestHandler::to_any_server();
        let mut request = get("https://x.test/");
        request.method.clear();
        let error = fails(&handler, request).await;
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}
