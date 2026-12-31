//! Port of `test_client.py`.

mod test_durable_ai_agent_client_get_agent {
    use agent_framework_core::Agent;

    use crate::caller::Counter;

    #[test]
    fn test_get_agent_returns_durable_agent_shim() {
        let agent = Counter::default().client().agent("assistant").unwrap();
        let agent: &dyn Agent = &agent;
        assert_eq!(agent.info().name.as_deref(), Some("assistant"));
    }

    #[test]
    fn test_get_agent_shim_has_correct_name() {
        let agent = Counter::default().client().agent("my_agent").unwrap();
        assert_eq!(agent.name(), "my_agent");
    }

    #[test]
    fn test_get_agent_multiple_times_returns_new_instances() {
        let client = Counter::default().client();
        let one = client.agent("assistant").unwrap().with_id("one");
        let two = client.agent("assistant").unwrap();
        assert_eq!((&*one.info().id, &*two.info().id), ("one", "assistant"));
    }

    #[test]
    fn test_get_agent_different_agents() {
        let client = Counter::default().client();
        assert_eq!(client.agent("agent1").unwrap().name(), "agent1");
        assert_eq!(client.agent("agent2").unwrap().name(), "agent2");
        assert!(client.agent("").is_err());
    }
}

mod test_durable_ai_agent_client_integration {
    use agent_framework_core::AgentExt;

    use crate::caller::{Counter, errors};

    #[tokio::test(start_paused = true)]
    async fn test_client_agent_has_working_run_method() {
        let desk = Counter::default();
        let agent = desk.client().agent("assistant").unwrap();
        let answer = agent.run("Hello").await.unwrap();
        // No worker is there.
        assert_eq!(errors(&answer)[0].0, "response_timeout");
        assert_eq!(desk.request().message, "Hello");
    }

    #[test]
    fn test_client_agent_can_create_sessions() {
        let agent = Counter::default().client().agent("assistant").unwrap();
        let address = |()| agent.create_session().address().unwrap().unwrap();
        let (one, two) = (address(()), address(()));
        assert_eq!(
            (one.name.as_str(), two.name.as_str()),
            ("assistant", "assistant")
        );
        assert_ne!(one.key, two.key);
    }
}

mod test_durable_ai_agent_client_polling_configuration {
    use std::time::Duration;

    use agent_framework_durable::Polling;

    use crate::caller::Counter;

    fn seconds(polling: Polling) -> (f64, f64, f64) {
        let client = Counter::default().client().with_polling(polling);
        let Polling {
            first,
            longest,
            limit,
            ..
        } = client.polling();
        (
            first.as_secs_f64(),
            longest.as_secs_f64(),
            limit.as_secs_f64(),
        )
    }

    #[test]
    fn test_client_uses_default_polling_parameters() {
        let polling = Counter::default().client().polling();
        assert_eq!(polling, Polling::default());
        // The time limit of Python, and the steps of .NET.
        assert_eq!(seconds(polling), (0.05, 3.0, 30.0));
    }

    #[test]
    fn test_client_accepts_custom_polling_parameters() {
        let polling = Polling::every(Duration::from_millis(500), 15);
        assert_eq!(seconds(polling), (0.5, 0.5, 7.5));
        assert_eq!(
            seconds(Polling::within(Duration::from_secs(5))),
            (0.05, 3.0, 5.0)
        );
    }

    #[test]
    fn test_client_validates_max_poll_retries() {
        let polling = Polling::every(Duration::from_secs(1), 0);
        assert_eq!(seconds(polling), (1.0, 1.0, 1.0));
    }

    #[test]
    fn test_client_validates_poll_interval_seconds() {
        assert_eq!(seconds(Polling::every(Duration::ZERO, 2)), (1.0, 1.0, 2.0));
        let mut polling = Polling::default();
        (polling.first, polling.longest, polling.limit) = Default::default();
        assert_eq!(seconds(polling), (0.05, 0.05, 0.05));
        assert_eq!(
            seconds(Polling::every(Duration::from_millis(2500), 1)).0,
            2.5
        );
    }
}
