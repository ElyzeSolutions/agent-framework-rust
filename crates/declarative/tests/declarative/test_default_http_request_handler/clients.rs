mod test_client_ownership {
    use agent_framework_declarative::DefaultHttpRequestHandler;
    use agent_framework_testkit::in_time;
    use futures_util::future::join_all;

    use super::super::{choosing, send};
    use crate::support::http::{get, pairs};
    use crate::support::site::{Reply, Site};

    const COOKIES: [(&str, &str); 2] = [
        ("Set-Cookie", "session=first; Path=/; HttpOnly"),
        ("Set-Cookie", "affinity=first; Path=/"),
    ];

    #[tokio::test]
    async fn test_owned_client_is_closed_on_aclose() {
        let site = Site::start(|_| Some(Reply::new(200, &COOKIES, ""))).await;
        for _ in 0..2 {
            let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
            send(&handler, get(&site.url)).await;
            send(&handler, get(&site.url)).await;
            drop(handler);
            in_time(site.is_left()).await;
        }
        assert_eq!(site.got().len(), 4);
        assert!(site.got().iter().all(|got| got.header("cookie").is_none()));
    }

    #[tokio::test]
    async fn test_owned_client_does_not_replay_response_cookies() {
        for has_function in [false, true] {
            for status in [200, 503] {
                let site = Site::start(move |got| {
                    let is_first = got.header("authorization") == Some("caller-a");
                    let (status, cookies) = if is_first {
                        (status, &COOKIES[..])
                    } else {
                        (200, &[][..])
                    };
                    Some(Reply::new(status, cookies, "ok"))
                })
                .await;
                let mut handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
                if has_function {
                    handler = choosing(handler, None).0;
                }
                let mut answers = Vec::new();
                for header in [
                    ("Authorization", "caller-a"),
                    ("Authorization", "caller-b"),
                    ("Cookie", "explicit=caller"),
                ] {
                    let mut request = get(&site.url);
                    request.headers = pairs(&[header]);
                    answers.push(send(&handler, request).await);
                }
                assert_eq!(answers[0].status, status);
                assert_eq!(answers[0].is_success(), status == 200);
                let cookies = answers[0].headers.iter();
                let cookies = cookies.filter(|(name, _)| name == "set-cookie");
                assert_eq!(cookies.count(), 2);
                assert!(answers[1].is_success());
                let sent = |name| {
                    let got = site.got();
                    let values = got.iter().map(|got| got.header(name).map(str::to_owned));
                    values.collect::<Vec<_>>()
                };
                let text = |text: &str| Some(text.to_owned());
                let callers = [text("caller-a"), text("caller-b"), None];
                assert_eq!(sent("authorization"), callers);
                assert_eq!(sent("cookie"), [None, None, text("explicit=caller")]);
            }
        }
    }

    #[tokio::test]
    async fn test_caller_owned_client_is_not_closed() {
        let site = Site::start(|_| Some(Reply::new(200, &[], "ok"))).await;
        let client = reqwest::Client::new();
        let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
        let handler = handler.client(client.clone());
        send(&handler, get(&site.url)).await;
        drop(handler);
        let answer = in_time(client.get(&site.url).send()).await.unwrap();
        assert_eq!(answer.status(), 200);
    }

    #[tokio::test]
    async fn test_concurrent_first_send_creates_single_owned_client() {
        let site = Site::start(|_| Some(Reply::new(200, &COOKIES, "ok"))).await;
        let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
        let answers = (0..8).map(|_| send(&handler, get(&site.url)));
        for answer in in_time(join_all(answers)).await {
            assert_eq!(answer.body, "ok");
        }
        assert_eq!(site.got().len(), 8);
        assert!(site.got().iter().all(|got| got.header("cookie").is_none()));
        drop(handler);
        in_time(site.is_left()).await;
    }
}

mod test_client_provider {
    use std::sync::Arc;
    use std::time::Duration;

    use agent_framework_declarative::{DefaultHttpRequestHandler, HttpClient, HttpRequestInfo};
    use agent_framework_transport::Body;
    use bytes::Bytes;
    use http::{Request, Response};
    use reqwest::redirect::Policy;

    use super::super::{URL, choosing, send};
    use crate::support::http::{Web, answer, get, pairs};
    use crate::support::site::{Reply, Site};

    #[tokio::test]
    async fn test_client_provider_receives_canonical_composed_url() {
        let query = "term=a%20b&download&x=1&y=2&x=3";
        let cases: [(&[(&str, &str)], &str); 3] = [
            (&[], ""),
            (&[("term", "c d"), ("q", "a&b")], "&term=c%20d&q=a%26b"),
            (&[("q", "café"), ("", "ignored")], "&q=caf%C3%A9"),
        ];
        for (parameters, more) in cases {
            let request = HttpRequestInfo {
                method: "POST".to_owned(),
                url: format!("https://API.EXAMPLE.TEST:443/items/../settings?{query}#details"),
                headers: pairs(&[("X-Request", "value")]),
                query_parameters: pairs(parameters),
                body: Some("request body".to_owned()),
                body_content_type: Some("text/plain".to_owned()),
                timeout: Some(Duration::from_millis(1500)),
                connection_name: Some("example-connection".to_owned()),
            };
            let web = Web::ok();
            let handler = DefaultHttpRequestHandler::to(["https://api.example.test"]).unwrap();
            let (handler, seen) = choosing(handler, Some(Arc::new(web.clone())));
            send(&handler, request.clone()).await;
            let target = format!("https://api.example.test/settings?{query}{more}");
            let expected = HttpRequestInfo {
                url: format!("{target}#details"),
                query_parameters: Vec::new(),
                ..request
            };
            assert_eq!(*seen.lock().unwrap(), [expected]);
            assert_eq!(web.one().uri().to_string(), target);
            assert_eq!(web.one().method(), "POST");
            assert_eq!(web.one().body(), "request body");
        }
    }

    const CREDENTIAL: &str = "Bearer synthetic-test-credential";

    #[tokio::test]
    async fn test_client_provider_credentials_match_canonical_path() {
        // This client stands for one that adds a login.
        fn login(request: &Request<Bytes>) -> Response<Body> {
            assert!(request.uri().path().starts_with("/items/"));
            answer(200, &[], CREDENTIAL)
        }
        for (path, status) in [
            ("items/list", 200),
            ("settings/update", 403),
            ("items/../settings/update", 403),
            ("items/%2e%2e/settings/update", 403),
        ] {
            let trusted: Arc<dyn HttpClient> = Arc::new(Web::new(login));
            let plain: Arc<dyn HttpClient> = Arc::new(Web::new(|_| answer(403, &[], "")));
            let handler = DefaultHttpRequestHandler::to_any_server();
            let handler = handler.choose_client(move |request| {
                let is_item = request.url.starts_with("https://api.example.test/items/");
                let client = Arc::clone(if is_item { &trusted } else { &plain });
                async move { Ok(Some(client)) }
            });
            let url = format!("https://api.example.test/{path}");
            let answer = send(&handler, HttpRequestInfo::new("POST", url)).await;
            assert_eq!(answer.status, status, "{path}");
        }
    }

    #[tokio::test]
    async fn test_provider_client_retains_redirect_behavior() {
        for follows in [false, true] {
            let site = Site::start(|got| {
                let next = [("Location", "/next")];
                let is_start = got.path() == "/start";
                Some(if is_start {
                    Reply::new(307, &next, "")
                } else {
                    Reply::new(200, &[], "ok")
                })
            })
            .await;
            let policy = if follows {
                Policy::limited(3)
            } else {
                Policy::none()
            };
            let client = reqwest::Client::builder().redirect(policy).build().unwrap();
            let handler = DefaultHttpRequestHandler::to([&site.url]).unwrap();
            let (handler, seen) = choosing(handler, Some(Arc::new(client)));
            let url = format!("{}/items/../start", site.url);
            let answer = send(&handler, get(&url)).await;
            assert_eq!(answer.status, if follows { 200 } else { 307 });
            let paths = &["/start", "/next"][..if follows { 2 } else { 1 }];
            assert_eq!(site.paths(), paths);
            assert_eq!(seen.lock().unwrap().len(), 1);
            assert_eq!(seen.lock().unwrap()[0].url, format!("{}/start", site.url));
        }
    }

    #[tokio::test]
    async fn test_client_provider_overrides_default() {
        let (primary, provided) = (Web::ok(), Web::new(|_| answer(200, &[], "provided")));
        let (handler, _) = choosing(primary.handler(), Some(Arc::new(provided)));
        assert_eq!(send(&handler, get(URL)).await.body, "provided");
        assert_eq!(primary.got().len(), 0);
    }

    #[tokio::test]
    async fn test_client_provider_returning_none_falls_back() {
        let primary = Web::new(|_| answer(200, &[], "primary"));
        let (handler, seen) = choosing(primary.handler(), None);
        assert_eq!(send(&handler, get(URL)).await.body, "primary");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }
}
