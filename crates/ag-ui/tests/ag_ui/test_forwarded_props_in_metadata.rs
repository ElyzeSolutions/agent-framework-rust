//! Values of the client that the server can read and the model must not see.

mod test_forwarded_props_in_session_metadata {
    use agent_framework_ag_ui::{AgUiAgent, RunFacts};
    use agent_framework_testkit::FakeClient;

    use crate::support::*;

    fn input() -> Value {
        json!({
            "thread_id": "secret-thread",
            "run_id": "secret-run",
            "forwarded_props": {"custom_flag": true},
            "messages": [{"role": "user", "content": "Hello"}],
        })
    }

    #[tokio::test]
    async fn test_forwarded_props_in_internal_metadata_keys() {
        let stub = Stub::new(&json!([]));
        play(&AgUiAgent::new(stub.clone()), &input()).await;
        let requests = stub.requests();
        let facts = requests[0].values.get::<RunFacts>().unwrap();
        assert_eq!(json!(facts.forwarded_props), json!({"custom_flag": true}));
        assert_eq!(facts.thread_id, "secret-thread");
        assert_eq!(facts.run_id, "secret-run");
        assert!(!format!("{:?}", requests[0].options).contains("custom_flag"));
    }

    #[tokio::test]
    async fn test_forwarded_props_filtered_from_client_metadata() {
        let client = FakeClient::new([says("Hi")]);
        play(&screen(&client, NO_TOOLS), &input()).await;
        let request = &client.requests()[0];
        let sent = format!("{}{:?}", messages_of(request), request.options);
        for hidden in ["custom_flag", "secret-thread", "secret-run"] {
            assert!(!sent.contains(hidden), "{hidden} in {sent}");
        }
    }
}
