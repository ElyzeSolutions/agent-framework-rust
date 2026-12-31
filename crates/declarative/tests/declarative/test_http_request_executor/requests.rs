mod test_request_composition {
    use serde_json::json;

    use super::super::run;
    use crate::support::http::{Stub, pairs};

    #[tokio::test]
    async fn test_default_method_is_get() {
        let stub = Stub::ok("");
        run(stub.clone(), json!({})).await;
        assert_eq!(stub.one().method, "GET");
    }

    #[tokio::test]
    async fn test_method_uppercased() {
        let stub = Stub::ok("");
        run(stub.clone(), json!({"method": "post"})).await;
        assert_eq!(stub.one().method, "POST");
    }

    #[tokio::test]
    async fn test_headers_are_forwarded_and_empty_skipped() {
        let stub = Stub::ok("");
        let headers = json!({
            "Accept": "application/json",
            "X-Empty": "",
            "Authorization": "Bearer token",
        });
        run(stub.clone(), json!({"headers": headers})).await;
        let mut sent = stub.one().headers;
        sent.sort();
        assert_eq!(
            sent,
            pairs(&[
                ("Accept", "application/json"),
                ("Authorization", "Bearer token")
            ])
        );
    }

    #[tokio::test]
    async fn test_query_parameters_stringified() {
        let stub = Stub::ok("");
        let query = json!({
            "name": "alpha",
            "limit": 10,
            "active": true,
            "ratio": 0.5,
            "missing": null,
        });
        run(stub.clone(), json!({"queryParameters": query})).await;
        let mut sent = stub.one().query_parameters;
        sent.sort();
        assert_eq!(
            sent,
            pairs(&[
                ("active", "true"),
                ("limit", "10"),
                ("name", "alpha"),
                ("ratio", "0.5")
            ])
        );
    }
}

mod test_body {
    use serde_json::{Value, json};

    use super::super::{definition, factory, run};
    use crate::support::http::Stub;

    /// Body and type of a request.
    async fn sent(body: Value) -> (Option<String>, Option<String>) {
        let stub = Stub::ok("");
        run(stub.clone(), json!({"method": "POST", "body": body})).await;
        (stub.one().body, stub.one().body_content_type)
    }

    #[tokio::test]
    async fn test_post_json_body_sets_content_type_and_serialises() {
        let (body, kind) = sent(json!({"kind": "json", "content": {"k": "v", "n": 1}})).await;
        assert_eq!(kind.as_deref(), Some("application/json"));
        let body: Value = serde_json::from_str(&body.unwrap()).unwrap();
        assert_eq!(body, json!({"k": "v", "n": 1}));
    }

    #[tokio::test]
    async fn test_post_raw_body_uses_declared_content_type() {
        let body = json!({"kind": "raw", "content": "raw body text", "contentType": "text/csv"});
        let (body, kind) = sent(body).await;
        assert_eq!(body.as_deref(), Some("raw body text"));
        assert_eq!(kind.as_deref(), Some("text/csv"));
    }

    #[tokio::test]
    async fn test_post_raw_body_without_content_type_defaults_to_text_plain() {
        let (body, kind) = sent(json!({"kind": "raw", "content": "plain body"})).await;
        assert_eq!(body.as_deref(), Some("plain body"));
        assert_eq!(kind.as_deref(), Some("text/plain"));
    }

    #[tokio::test]
    async fn test_long_form_body_kinds_accepted() {
        let (body, kind) = sent(json!({"kind": "JsonRequestContent", "content": {"k": 1}})).await;
        assert_eq!(body.as_deref(), Some(r#"{"k":1}"#));
        assert_eq!(kind.as_deref(), Some("application/json"));
        let (body, kind) = sent(json!({"$kind": "RawRequestContent", "content": "x"})).await;
        assert_eq!(body.as_deref(), Some("x"));
        assert_eq!(kind.as_deref(), Some("text/plain"));
        assert_eq!(
            sent(json!({"kind": "NoRequestContent"})).await,
            (None, None)
        );
    }

    /// Here the mistake shows when the workflow is built.
    #[test]
    fn test_unknown_body_kind_raises() {
        let cases = [
            (json!({"kind": "weirdform", "content": "x"}), "weirdform"),
            (json!({"content": "x"}), "has no 'kind'"),
            (json!("x"), "must be a map"),
        ];
        for (body, text) in cases {
            let definition = definition(json!({"body": body}));
            let workflow = factory(Stub::ok("")).workflow_from_value(&definition.into());
            let error = workflow.unwrap_err().to_string();
            assert!(error.contains(text), "{error}");
        }
    }

    #[tokio::test]
    async fn test_no_body_omitted() {
        let stub = Stub::ok("");
        run(stub.clone(), json!({})).await;
        assert_eq!(stub.one().body, None);
        assert_eq!(stub.one().body_content_type, None);
    }
}

mod test_connection {
    use serde_json::json;

    use super::super::run;
    use crate::support::http::Stub;

    #[tokio::test]
    async fn test_connection_name_forwarded() {
        let stub = Stub::ok("");
        let fields = json!({"connection": {"name": "my-connection"}});
        run(stub.clone(), fields).await;
        assert_eq!(stub.one().connection_name.as_deref(), Some("my-connection"));
    }
}

mod test_timeout {
    use std::time::Duration;

    use serde_json::json;

    use super::super::run;
    use crate::support::http::Stub;

    #[tokio::test]
    async fn test_timeout_ms_forwarded() {
        for time in [json!(2500), json!("2500"), json!("=2000 + 500")] {
            let stub = Stub::ok("");
            run(stub.clone(), json!({"requestTimeoutInMilliseconds": time})).await;
            assert_eq!(stub.one().timeout, Some(Duration::from_millis(2500)));
        }
    }

    #[tokio::test]
    async fn test_timeout_ms_zero_treated_as_unset() {
        for time in [json!(0), json!(-1), json!("soon"), json!(null)] {
            let stub = Stub::ok("");
            run(stub.clone(), json!({"requestTimeoutInMilliseconds": time})).await;
            assert_eq!(stub.one().timeout, None);
        }
    }
}
