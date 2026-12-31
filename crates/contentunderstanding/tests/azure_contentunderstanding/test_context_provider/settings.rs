//! What a program can set.

mod test_init {
    use std::time::Duration;

    use agent_framework_contentunderstanding::{
        ContentUnderstandingClient, ContentUnderstandingProvider, OutputSections,
    };
    use agent_framework_core::types::ErrorKind;
    use agent_framework_core::{ContextProvider, Environment, Settings};
    use agent_framework_testkit::FakeTransport;
    use agent_framework_transport::token_from;

    use crate::support::provider;

    fn settings(environment: Environment) -> Settings {
        Settings::new("AZURE_CONTENTUNDERSTANDING_").with_environment(environment)
    }

    fn environment() -> Environment {
        Environment::empty().with(
            "AZURE_CONTENTUNDERSTANDING_ENDPOINT",
            "https://env-test.cognitiveservices.azure.com/",
        )
    }

    fn credential() -> impl agent_framework_transport::TokenCredential {
        token_from(|| std::future::ready(Ok("token".to_owned())))
    }

    #[test]
    fn test_default_values() {
        let provider = provider(&FakeTransport::new());
        assert_eq!(provider.analyzer_id(), None);
        assert_eq!(provider.max_wait(), Some(Duration::from_secs(5)));
        let both = OutputSections {
            markdown: true,
            fields: true,
        };
        assert_eq!(provider.output(), both);
        assert_eq!(provider.id(), "azure_contentunderstanding");
    }

    #[test]
    fn test_custom_values() {
        let provider = provider(&FakeTransport::new())
            .with_analyzer("prebuilt-invoice")
            .with_max_wait(Duration::from_secs(10))
            .with_output(OutputSections::MARKDOWN)
            .with_id("custom_cu");
        assert_eq!(provider.analyzer_id(), Some("prebuilt-invoice"));
        assert_eq!(provider.max_wait(), Some(Duration::from_secs(10)));
        assert_eq!(provider.output(), OutputSections::MARKDOWN);
        assert_eq!(provider.id(), "custom_cu");
    }

    #[test]
    fn test_max_wait_none() {
        let provider = provider(&FakeTransport::new()).with_max_wait(None);
        assert_eq!(provider.max_wait(), None);
    }

    #[test]
    fn test_endpoint_from_env_var() {
        let settings = settings(environment());
        let client = ContentUnderstandingClient::from_settings(&settings, credential()).unwrap();
        let shown = format!("{:?}", ContentUnderstandingProvider::new(client));
        assert!(
            shown.contains("env-test.cognitiveservices.azure.com"),
            "{shown}"
        );
    }

    #[test]
    fn test_explicit_endpoint_overrides_env_var() {
        let endpoint = "https://explicit.cognitiveservices.azure.com/";
        let given = settings(environment()).required("endpoint", Some(endpoint.to_owned()));
        assert_eq!(given.unwrap(), endpoint);
        let client = ContentUnderstandingClient::with_token(endpoint, credential()).unwrap();
        assert!(format!("{client:?}").contains("explicit.cognitiveservices.azure.com"));
    }

    #[test]
    fn test_missing_endpoint_raises() {
        let settings = settings(Environment::empty());
        let error = ContentUnderstandingClient::from_settings(&settings, credential()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
        assert!(
            error.to_string().to_lowercase().contains("endpoint"),
            "{error}"
        );
    }

    /// The compiler asks for a credential. Only an empty key is still possible.
    #[test]
    fn test_missing_credential_raises() {
        let endpoint = "https://test.cognitiveservices.azure.com/";
        let error = ContentUnderstandingClient::with_key(endpoint, " ").unwrap_err();
        assert!(
            error.to_string().contains("credential is required"),
            "{error}"
        );
    }
}
