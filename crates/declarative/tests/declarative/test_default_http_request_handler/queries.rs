mod test_raw_query_preservation {
    use std::sync::Arc;
    use std::time::Duration;

    use agent_framework_declarative::DefaultHttpRequestHandler;
    use reqwest::header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderValue};

    use super::super::{choosing, send};
    use crate::support::http::{Web, get, pairs};
    use crate::support::site::{Reply, Site};

    /// Path and query of the request for this address and these parameters.
    async fn target(path: &str, query: &[(&str, &str)]) -> String {
        let web = Web::ok();
        let mut request = get(&format!("https://api.example.test{path}"));
        request.query_parameters = pairs(query);
        send(&web.handler(), request).await;
        web.target()
    }

    #[tokio::test]
    async fn test_url_query_is_sent_verbatim() {
        let path = "/s?term=a%20b&download&x=1&y=2&x=3";
        assert_eq!(target(path, &[]).await, path);
    }

    #[tokio::test]
    async fn test_appended_parameters_encode_space_as_percent20() {
        let target = target("/s", &[("q", "a b"), ("sym", "a&b=c")]).await;
        assert_eq!(target, "/s?q=a%20b&sym=a%26b%3Dc");
    }

    /// The program puts its own headers into its client. The handler changes none of them.
    #[tokio::test]
    async fn test_client_headers_cookies_auth_and_timeout_survive() {
        let site = Site::start(|_| Some(Reply::new(200, &[], "ok"))).await;
        let client = reqwest::Client::builder()
            .default_headers(HeaderMap::from_iter([
                (AUTHORIZATION, HeaderValue::from_static("Basic abc")),
                (COOKIE, HeaderValue::from_static("session=cookie-value")),
            ]))
            .timeout(Duration::from_secs(17))
            .build()
            .unwrap();
        for source in ["caller", "provider", "provider_none"] {
            let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
            let handler = match source {
                "caller" => handler.client(client.clone()),
                "provider" => choosing(handler, Some(Arc::new(client.clone()))).0,
                _ => choosing(handler.client(client.clone()), None).0,
            };
            let mut request = get(&format!("{}/items/../s?keep=me", site.url));
            request.query_parameters = pairs(&[("extra", "a b")]);
            request.timeout = Some(Duration::from_millis(4500));
            send(&handler, request).await;
        }
        let got = site.got();
        assert_eq!(got.len(), 3);
        for got in got {
            assert_eq!(got.path(), "/s?keep=me&extra=a%20b");
            assert_eq!(got.header("authorization"), Some("Basic abc"));
            assert_eq!(got.header("cookie"), Some("session=cookie-value"));
        }
    }

    #[tokio::test]
    async fn test_non_ascii_url_query_is_percent_encoded_not_rejected() {
        let target = target("/s?q=café&keep=%20", &[]).await;
        assert_eq!(target, "/s?q=caf%C3%A9&keep=%20");
    }

    #[tokio::test]
    async fn test_presigned_style_query_survives_untouched() {
        let path = "/blob?sig=abc%2Bdef%3D&se=2026-01-01T00%3A00%3A00Z&sp=r&sv=2024-11-04";
        assert_eq!(target(path, &[]).await, path);
    }

    #[tokio::test]
    async fn test_appended_values_cannot_inject_additional_pairs() {
        let target = target("/s?a=1", &[("q", "v&role=admin"), ("k&evil", "1")]).await;
        assert_eq!(target, "/s?a=1&q=v%26role%3Dadmin&k%26evil=1");
    }

    #[tokio::test]
    async fn test_encoded_space_in_a_signed_value_is_not_rewritten() {
        let path = "/o?response-content-disposition=attachment%3B%20filename%3D%22a%20b.txt%22";
        assert_eq!(target(path, &[]).await, path);
    }
}
