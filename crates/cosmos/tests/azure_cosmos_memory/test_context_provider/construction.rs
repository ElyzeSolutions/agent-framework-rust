//! The settings.

mod test_init {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::types::{ErrorKind, Result};
    use agent_framework_core::{BoxFuture, ContextProvider};
    use agent_framework_cosmos::{
        Cadence, CosmosMemory, CosmosMemoryBuilder, DEFAULT_CONTEXT_PROMPT, Environment,
        MemoryClient, MemoryConnection, MemoryKind, TokenCredential,
    };

    use crate::recorder::Recorder;
    use crate::support::logs::logs_of;

    fn supplied() -> (Arc<Recorder>, CosmosMemoryBuilder) {
        let recorder = Arc::new(Recorder::default());
        let client: Arc<Recorder> = Arc::clone(&recorder);
        let builder = CosmosMemory::builder().memory_client(client);
        (recorder, builder.environment(Environment::empty()))
    }

    /// Builds a provider that makes its own client, and returns what the client got.
    fn made(builder: CosmosMemoryBuilder) -> Result<(CosmosMemory, MemoryConnection)> {
        let seen = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&seen);
        let memory = builder
            .client_factory(move |connection| {
                *slot.lock().unwrap() = Some(connection);
                Ok(Arc::new(Recorder::default()))
            })
            .build()?;
        let connection = seen.lock().unwrap().take().unwrap();
        Ok((memory, connection))
    }

    fn settings() -> CosmosMemoryBuilder {
        CosmosMemory::builder()
            .environment(Environment::empty())
            .cosmos_endpoint("https://test.documents.azure.com:443/")
            .cosmos_database("test_db")
            .foundry_endpoint("https://test.ai.azure.com")
            .embedding_model("text-embedding-3-large")
            .chat_model("gpt-4o-mini")
    }

    #[test]
    fn test_init_with_all_params() {
        let (recorder, builder) = supplied();
        let memory = builder
            .source_id("test_memory")
            .top_k(10)
            .min_confidence(0.8)
            .memory_kinds([MemoryKind::Fact, MemoryKind::Episodic])
            .context_prompt("Custom prompt:")
            .auto_extract(true)
            .build()
            .unwrap();
        assert_eq!(memory.id(), "test_memory");
        assert_eq!(memory.top_k(), 10);
        assert!((memory.min_confidence() - 0.8).abs() < f64::EPSILON);
        assert_eq!(
            memory.memory_kinds(),
            [MemoryKind::Fact, MemoryKind::Episodic]
        );
        assert_eq!(memory.context_prompt(), "Custom prompt:");
        assert!(memory.auto_extract());
        assert!(!memory.owns_client());
        let client: Arc<dyn MemoryClient> = recorder;
        assert!(Arc::ptr_eq(memory.memory_client(), &client));
    }

    #[test]
    fn test_init_default_values() {
        let memory = supplied().1.build().unwrap();
        assert_eq!(memory.id(), "cosmos_memory");
        assert_eq!(memory.top_k(), 5);
        assert!((memory.min_confidence() - 0.7).abs() < f64::EPSILON);
        assert_eq!(
            memory.memory_kinds(),
            [MemoryKind::Fact, MemoryKind::Procedural]
        );
        assert_eq!(memory.context_prompt(), DEFAULT_CONTEXT_PROMPT);
        assert!(memory.auto_extract());
        let empty = supplied().1.memory_kinds([]).build().unwrap();
        assert_eq!(empty.memory_kinds(), memory.memory_kinds());
    }

    #[test]
    fn test_init_rejects_non_positive_top_k() {
        for top_k in [0, -1] {
            let error = supplied().1.top_k(top_k).build().unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert_eq!(error.message(), "top_k must be greater than 0");
        }
    }

    #[test]
    fn test_init_rejects_min_confidence_outside_documented_range() {
        for confidence in [-0.1, 1.01, f64::NAN, f64::INFINITY] {
            let error = supplied().1.min_confidence(confidence).build().unwrap_err();
            assert_eq!(
                error.message(),
                "min_confidence must be between 0.0 and 1.0"
            );
        }
    }

    #[test]
    fn test_init_accepts_boundary_search_params() {
        for confidence in [0.0, 1.0] {
            let builder = supplied().1.top_k(1).min_confidence(confidence);
            let memory = builder.build().unwrap();
            assert_eq!(memory.top_k(), 1);
            assert!((memory.min_confidence() - confidence).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn test_init_creates_client_when_none() {
        let (memory, connection) = made(settings()).unwrap();
        assert!(memory.owns_client());
        // The client decides what it does without a credential.
        assert!(connection.credential.is_none());
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            connection.user_agent,
            format!("agent-framework-rust/{version} agent-framework-azure-cosmos-memory/{version}")
        );
        assert_eq!(
            connection.cosmos_endpoint,
            "https://test.documents.azure.com:443/"
        );
        assert_eq!(connection.cosmos_database, "test_db");
        assert_eq!(connection.embedding_model, "text-embedding-3-large");
        assert_eq!(connection.chat_model, "gpt-4o-mini");
    }

    struct Token;

    impl TokenCredential for Token {
        fn token<'a>(
            &'a self,
            _: &'a str,
        ) -> BoxFuture<'a, Result<Arc<str>, Box<dyn std::error::Error + Send + Sync>>> {
            Box::pin(async { Ok("token".into()) })
        }
    }

    /// One credential is for both services: it gets the scope of the service with each question.
    #[test]
    fn test_init_wires_explicit_credential() {
        let credential: Arc<dyn TokenCredential> = Arc::new(Token);
        let builder = settings().credential(Arc::clone(&credential));
        let (_, connection) = made(builder).unwrap();
        assert!(Arc::ptr_eq(
            connection.credential.as_ref().unwrap(),
            &credential
        ));
        // The ready client takes it too.
        let memory = settings().credential(credential).build().unwrap();
        assert!(memory.owns_client());
        // Without one the ready client says what is missing.
        let error = settings().build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
        assert!(error.message().contains("credential"));
    }

    fn assert_missing(builder: CosmosMemoryBuilder, name: &str) {
        let error = made(builder).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::SettingNotFound);
        assert!(error.message().contains(name), "{error}");
    }

    fn empty() -> CosmosMemoryBuilder {
        CosmosMemory::builder().environment(Environment::empty())
    }

    #[test]
    fn test_init_raises_without_endpoints() {
        assert_missing(empty(), "cosmos_endpoint");
    }

    #[test]
    fn test_init_raises_without_foundry() {
        let builder = empty().cosmos_endpoint("https://test.documents.azure.com:443/");
        assert_missing(builder, "foundry_endpoint");
    }

    #[test]
    fn test_init_raises_without_models() {
        let builder = || {
            let builder = empty().cosmos_endpoint("https://test.documents.azure.com:443/");
            builder.foundry_endpoint("https://test.ai.azure.com")
        };
        assert_missing(builder(), "embedding_model");
        assert_missing(builder().embedding_model("e"), "chat_model");
    }

    fn with_environment(environment: Environment) -> MemoryConnection {
        let builder = CosmosMemory::builder()
            .environment(environment)
            .cosmos_endpoint("https://test.documents.azure.com:443/")
            .embedding_model("text-embedding-3-large")
            .chat_model("gpt-4o-mini");
        made(builder).unwrap().1
    }

    const PREFERRED: &str = "https://preferred.ai.azure.com/api/projects/test";
    const LEGACY: &str = "https://legacy.ai.azure.com/api/projects/test";

    #[test]
    fn test_init_prefers_foundry_project_endpoint_env() {
        let environment = Environment::empty()
            .with("FOUNDRY_PROJECT_ENDPOINT", PREFERRED)
            .with("FOUNDRY_ENDPOINT", LEGACY);
        assert_eq!(with_environment(environment).foundry_endpoint, PREFERRED);
    }

    #[test]
    fn test_init_accepts_legacy_foundry_endpoint_env() {
        let environment = Environment::empty().with("FOUNDRY_ENDPOINT", LEGACY);
        let connection = with_environment(environment);
        assert_eq!(connection.foundry_endpoint, LEGACY);
        assert_eq!(connection.cosmos_database, "ai_memory");
    }

    fn every_ten() -> Cadence {
        Cadence {
            fact_extraction_every_n: Some(10),
            ..Cadence::default()
        }
    }

    #[test]
    fn test_init_processor_config_forwarded_to_built_client() {
        let (_, connection) = made(settings().cadence(every_ten())).unwrap();
        assert_eq!(connection.cadence, Some(every_ten()));
    }

    #[test]
    fn test_auto_extract_false_zeroes_extraction_cadence() {
        let expected = Cadence {
            fact_extraction_every_n: Some(0),
            thread_summary_every_n: Some(0),
            user_summary_every_n: Some(0),
            ..Cadence::default()
        };
        let (_, connection) = made(settings().auto_extract(false)).unwrap();
        assert_eq!(connection.cadence, Some(expected));
        // It wins over other settings.
        let builder = settings().cadence(every_ten()).auto_extract(false);
        assert_eq!(made(builder).unwrap().1.cadence, Some(expected));
    }

    #[test]
    fn test_default_cadence_thresholds_is_none() {
        assert_eq!(made(settings()).unwrap().1.cadence, None);
    }

    #[test]
    fn test_supplied_client_ignores_construction_options() {
        for (auto_extract, names) in [
            (true, "processor_config is ignored"),
            (false, "auto_extract=False, processor_config are ignored"),
        ] {
            let (_, builder) = supplied();
            let builder = builder
                .cadence(every_ten())
                .auto_extract(auto_extract)
                .top_k(7)
                .min_confidence(0.8)
                .memory_kinds([MemoryKind::Episodic])
                .context_prompt("Selected memories:")
                .client_factory(|_| panic!("the provider has a client"));
            let (memory, logs) = logs_of(|| builder.build().unwrap());
            assert_eq!(memory.top_k(), 7);
            assert_eq!(memory.memory_kinds(), [MemoryKind::Episodic]);
            assert_eq!(memory.context_prompt(), "Selected memories:");
            assert_eq!(logs.len(), 1);
            let expected = format!("{names} when memory_client is supplied");
            assert!(logs[0].contains(&expected), "{logs:?}");
        }
    }
}
