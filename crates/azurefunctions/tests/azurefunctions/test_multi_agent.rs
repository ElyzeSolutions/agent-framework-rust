mod test_multi_agent_init {
    use std::sync::Arc;

    use agent_framework_azurefunctions::{AppSettings, FunctionApp};

    use crate::host::{Echo, app};

    pub(super) const TWO: &str = "different registrations must not share a durable identity";

    #[test]
    fn test_init_with_agents_list() {
        let (one, two) = (Echo::named("Agent1"), Echo::named("Agent2"));

        let app = app([Arc::clone(&one), Arc::clone(&two)]);

        assert_eq!(app.agents().count(), 2);
        assert!(Arc::ptr_eq(app.agent("Agent1").unwrap(), &one));
        assert!(Arc::ptr_eq(app.agent("Agent2").unwrap(), &two));
    }

    #[test]
    fn test_init_with_empty_agents_list() {
        assert_eq!(app([]).agents().count(), 0);
    }

    #[test]
    fn test_init_with_no_agents() {
        let app = FunctionApp::new(AppSettings::default());

        assert_eq!(app.agents().count(), 0);
    }

    #[test]
    fn test_init_with_duplicate_agent_names() {
        let mut app = app([Echo::named("TestAgent")]);

        let error = app.add_agent(Echo::named("TestAgent")).unwrap_err();

        assert!(error.to_string().contains(TWO), "{error}");
    }

    #[test]
    fn test_init_with_case_insensitive_duplicate_agent_names_rejects_second_agent() {
        let mut app = app([Echo::named("TestAgent")]);

        let error = app.add_agent(Echo::named("testagent")).unwrap_err();

        assert!(error.to_string().contains(TWO), "{error}");
    }

    #[test]
    fn test_init_with_agent_without_name() {
        let mut app = app([Echo::named("Agent1")]);

        assert!(app.add_agent(Echo::without_name()).is_err());
        assert_eq!(app.agents().count(), 1);
    }
}

mod test_add_agent_method {
    use std::sync::Arc;
    use std::time::Duration;

    use agent_framework_azurefunctions::{AgentOptions, AppSettings, Configure};

    use super::test_multi_agent_init::TWO;
    use crate::host::{Echo, app, app_with};

    fn window(seconds: u64) -> AgentOptions {
        let configure: Configure =
            Arc::new(move |agent| agent.with_delivery_window(Duration::from_secs(seconds)));
        AgentOptions {
            configure: Some(configure),
            ..AgentOptions::default()
        }
    }

    fn quiet() -> AppSettings {
        AppSettings {
            health_check: false,
            ..AppSettings::default()
        }
    }

    #[test]
    fn test_add_agent_to_empty_app() {
        let agent = Echo::named("NewAgent");
        let mut app = app([]);

        app.add_agent(Arc::clone(&agent)).unwrap();

        assert_eq!(app.agents().count(), 1);
        assert!(Arc::ptr_eq(app.agent("NewAgent").unwrap(), &agent));
    }

    #[test]
    fn test_add_multiple_agents() {
        let mut app = app([]);

        app.add_agent(Echo::named("Agent1")).unwrap();
        app.add_agent(Echo::named("Agent2")).unwrap();

        assert_eq!(app.agents().count(), 2);
        assert!(app.agent("Agent1").is_some() && app.agent("Agent2").is_some());
    }

    #[test]
    fn test_add_agent_with_duplicate_name_skips() {
        let agent = Echo::named("MyAgent");
        let mut app = app([Arc::clone(&agent)]);
        let functions = app.functions().unwrap();

        app.add_agent(agent).unwrap();

        assert_eq!(app.agents().count(), 1);
        assert_eq!(app.functions().unwrap(), functions);
    }

    #[test]
    fn test_add_agent_with_duplicate_name_rejects_different_agent() {
        let old = Echo::named("MyAgent");
        let mut app = app([Arc::clone(&old)]);

        let error = app.add_agent(Echo::named("MyAgent")).unwrap_err();

        assert!(error.to_string().contains(TWO), "{error}");
        assert!(Arc::ptr_eq(app.agent("MyAgent").unwrap(), &old));
    }

    #[test]
    fn test_add_agent_with_case_insensitive_duplicate_name_rejects() {
        let mut app = app([Echo::named("MyAgent")]);

        let error = app.add_agent(Echo::named("myagent")).unwrap_err();

        assert!(error.to_string().contains(TWO), "{error}");
    }

    #[test]
    fn test_add_agent_reuses_same_registration_identity_with_identical_configuration() {
        let (agent, options) = (Echo::named("SharedAgent"), window(60));
        let mut app = app_with(quiet(), []);

        app.add_agent_with(Arc::clone(&agent), options.clone())
            .unwrap();
        app.add_agent_with(agent, options).unwrap();

        assert_eq!(app.agents().count(), 1);
    }

    #[test]
    fn test_add_agent_rejects_same_name_with_different_configuration() {
        let agent = Echo::named("SharedAgent");
        let mut app = app_with(quiet(), []);
        app.add_agent_with(Arc::clone(&agent), window(60)).unwrap();

        let error = app.add_agent_with(agent, window(30)).unwrap_err();

        assert!(error.to_string().contains("different settings"), "{error}");
    }

    #[test]
    fn test_add_agent_to_app_with_existing_agents() {
        let mut app = app([Echo::named("Agent1")]);

        app.add_agent(Echo::named("Agent2")).unwrap();

        assert_eq!(app.agents().count(), 2);
        assert!(app.agent("Agent1").is_some() && app.agent("Agent2").is_some());
    }

    #[test]
    fn test_add_agent_without_name_raises_error() {
        let error = app([]).add_agent(Echo::without_name()).unwrap_err();

        let text = "Agent does not have a 'name' attribute";
        assert!(error.to_string().contains(text), "{error}");
    }
}

mod test_health_check_with_multiple_agents {
    use serde_json::Value;

    use crate::host::{Echo, Host, app};

    #[test]
    fn test_health_check_returns_all_agents() {
        let host = Host::new(app([Echo::named("Agent1"), Echo::named("Agent2")]));

        let reply = host.app.health();

        assert_eq!(reply.status, 200);
        let body: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(body["agent_count"], 2);
        assert_eq!(body["agents"][0]["name"], "Agent1");
        assert_eq!(body["agents"][1]["name"], "Agent2");
    }
}
