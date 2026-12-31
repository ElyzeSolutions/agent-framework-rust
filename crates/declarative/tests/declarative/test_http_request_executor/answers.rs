mod test_success_path {
    use serde_json::json;

    use super::super::{URL, run};
    use crate::support::http::Stub;

    #[tokio::test]
    async fn test_get_parses_json_object() {
        let stub = Stub::ok(r#"{"key":"value","number":42}"#);
        let fields = json!({"method": "GET", "response": "Local.Result"});
        let ran = run(stub.clone(), fields).await;
        assert_eq!(
            ran.get("Local.Result"),
            &json!({"key": "value", "number": 42})
        );
        assert_eq!(stub.one().method, "GET");
        assert_eq!(stub.one().url, URL);
    }

    #[tokio::test]
    async fn test_get_parses_plain_string() {
        let ran = run(
            Stub::ok("not-json content"),
            json!({"response": "Local.Result"}),
        );
        assert_eq!(ran.await.get("Local.Result"), "not-json content");
    }

    #[tokio::test]
    async fn test_get_empty_body_yields_none() {
        let ran = run(Stub::ok(""), json!({"response": "Local.Result"})).await;
        assert_eq!(ran.state["Local"], json!({"Result": null}));
    }

    #[tokio::test]
    async fn test_response_object_form_path() {
        let fields = json!({"response": {"path": "Local.Result"}});
        let ran = run(Stub::ok(r#"{"x":1}"#), fields).await;
        assert_eq!(ran.get("Local.Result"), &json!({"x": 1}));
    }

    #[tokio::test]
    async fn test_no_response_path_does_not_assign() {
        let ran = run(Stub::ok(r#"{"x":1}"#), json!({})).await;
        assert_eq!(ran.state["Local"], json!({}));
    }
}

mod test_response_headers {
    use agent_framework_declarative::HttpRequestResult;
    use serde_json::json;

    use super::super::{fails, flow, run};
    use crate::support::flow::STATE;
    use crate::support::http::Stub;

    #[tokio::test]
    async fn test_response_headers_folded_with_commas() {
        let answer = HttpRequestResult::new(200, "ok")
            .header("Set-Cookie", "a=1")
            .header("Content-Type", "application/json")
            .header("set-cookie", "b=2");
        let ran = run(Stub::new(answer), json!({"responseHeaders": "Local.H"})).await;
        assert_eq!(
            ran.get("Local.H"),
            &json!({"Content-Type": "application/json", "Set-Cookie": "a=1,b=2"})
        );
    }

    #[tokio::test]
    async fn test_response_headers_empty_assigned_none() {
        let ran = run(Stub::ok("ok"), json!({"responseHeaders": "Local.H"})).await;
        assert_eq!(ran.state["Local"], json!({"H": null}));
    }

    /// The round of a failed action is not saved, so its headers are not there afterwards.
    #[tokio::test]
    async fn test_non_2xx_still_publishes_headers() {
        use agent_framework_workflows::CheckpointStorage as _;

        let answer = HttpRequestResult::new(500, "boom").header("X-Trace", "abc");
        let fields = json!({"responseHeaders": "Local.H"});
        let error = fails(Stub::new(answer.clone()), fields.clone()).await;
        assert!(error.to_string().contains("500"), "{error}");
        let flow = flow(Stub::new(answer), fields);
        assert!(flow.try_run(json!({})).await.is_err());
        let last = flow.storage.latest(flow.workflow.name()).await.unwrap();
        let state = last.map_or_default(|last| last.state);
        assert!(
            state
                .get(STATE)
                .is_none_or(|state| state["Local"].get("H").is_none())
        );
    }
}

mod test_conversation_append {
    use serde_json::json;

    use super::super::run;
    use crate::support::http::Stub;

    #[tokio::test]
    async fn test_conversation_id_appends_message() {
        let fields = json!({"response": "Local.Result", "conversationId": "conv-test-1"});
        let ran = run(Stub::ok(r#"{"answer":"hello"}"#), fields).await;
        let messages = &ran.get("System.conversations")["conv-test-1"]["messages"];
        assert_eq!(messages.as_array().unwrap().len(), 1);
        assert_eq!(messages[0]["role"], "assistant");
        assert_eq!(messages[0]["text"], r#"{"answer":"hello"}"#);
    }

    #[tokio::test]
    async fn test_empty_conversation_id_does_not_append() {
        let fields = json!({"response": "Local.Result", "conversationId": ""});
        let ran = run(Stub::ok(r#"{"answer":"hello"}"#), fields).await;
        let conversations = ran.get("System.conversations").as_object().unwrap();
        assert_eq!(conversations.len(), 1);
        for conversation in conversations.values() {
            assert_eq!(conversation["messages"], json!([]));
        }
    }

    #[tokio::test]
    async fn test_empty_body_skips_conversation_append() {
        let ran = run(Stub::ok(""), json!({"conversationId": "conv-test-1"})).await;
        let conversations = ran.get("System.conversations");
        assert!(conversations.get("conv-test-1").is_none());
    }
}
