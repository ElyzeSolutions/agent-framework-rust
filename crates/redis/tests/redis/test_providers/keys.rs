//! The keys of the sessions.

mod test_redis_history_provider_redis_key {
    use std::collections::BTreeSet;

    use agent_framework_core::{HistoryStore, Session};
    use agent_framework_redis::{
        RedisConnection, RedisHistory, RedisHistoryBuilder, RedisSettings,
    };
    use agent_framework_testkit::Logs;
    use agent_framework_types::{ErrorKind, Message};

    use crate::support::Fake;
    use crate::support::talk::builder;

    fn local() -> RedisHistoryBuilder {
        RedisHistory::builder(RedisConnection::new(&RedisSettings::new()).unwrap())
    }

    #[test]
    fn test_scoped_key_is_deterministic_and_encodes_opaque_components() {
        let store = local()
            .source_id("source:one")
            .key_prefix("messages:one")
            .tenant_id("tenant/one")
            .application_id("Application One")
            .agent_id("agent:one")
            .build()
            .unwrap();
        let session = Session::with_id("session/one");
        let key = store.key_of(&session);
        assert_eq!(key, store.key_of(&session));
        assert_eq!(key.split('|').nth(1), Some("v2"));
        assert!(!key.contains(':'), "{key}");
        for part in [
            "messages:one",
            "tenant/one",
            "Application One",
            "agent:one",
            "source:one",
            "session/one",
        ] {
            assert!(!key.contains(part), "{key}");
        }
    }

    #[test]
    fn test_scoped_key_isolates_each_boundary() {
        let scopes = [
            ["source-a", "tenant-a", "app-a", "agent-a"],
            ["source-b", "tenant-a", "app-a", "agent-a"],
            ["source-a", "tenant-b", "app-a", "agent-a"],
            ["source-a", "tenant-a", "app-b", "agent-a"],
            ["source-a", "tenant-a", "app-a", "agent-b"],
        ];
        let keys = scopes.map(|[source, tenant, application, agent]| {
            let store = local().source_id(source).tenant_id(tenant);
            let store = store.application_id(application).agent_id(agent);
            let session = Session::with_id("shared-session");
            store.build().unwrap().key_of(&session)
        });
        assert_eq!(BTreeSet::from(keys).len(), scopes.len());
    }

    fn refused(builder: RedisHistoryBuilder, text: &str) {
        let error = builder.build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains(text), "{error}");
    }

    #[test]
    fn test_scoped_format_requires_application_id() {
        refused(local(), "application_id");
        refused(local().application_id(""), "application_id");
    }

    #[test]
    fn test_scoped_format_rejects_empty_optional_scope() {
        let app = || local().application_id("app");
        refused(app().tenant_id(""), "tenant_id");
        refused(app().agent_id(""), "agent_id");
    }

    /// A session without an id gets its own one in Rust. So two of them never have the same list.
    #[test]
    fn test_scoped_format_requires_session_id() {
        let store = local().application_id("app").build().unwrap();
        let keys = [Session::new(), Session::with_id(""), Session::with_id("")];
        let keys = keys.map(|session| store.key_of(&session));
        assert!(keys.iter().all(|key| !key.ends_with('|')), "{keys:?}");
        assert_eq!(BTreeSet::from(keys).len(), 3);
    }

    #[tokio::test]
    async fn test_scoped_operations_use_only_the_scoped_key() {
        let fake = Fake::new().await;
        let store = builder(&fake).tenant_id("tenant").agent_id("agent");
        let store = store.application_id("app").build().unwrap();
        let session = Session::with_id("session");
        let message = Message::user("hello").with_id("m1");
        store.load(&session).await.unwrap();
        store
            .save(&session, std::slice::from_ref(&message))
            .await
            .unwrap();
        store.clear(&session).await.unwrap();
        let key = store.key_of(&session);
        assert_eq!(key, "chat_messages|v2|tenant|app|agent|mem|session");
        let commands = fake.commands("");
        let keys = commands.iter().filter_map(|command| command.get(1));
        assert!(keys.clone().all(|used| used == key.as_bytes()));
        assert!(keys.count() > 3);
        let pushed = fake.commands("RPUSH").remove(0);
        assert_eq!(pushed[1], key.as_bytes());
        let row: Message = serde_json::from_slice(&pushed[2]).unwrap();
        assert_eq!((row, pushed.len()), (message, 3));
        assert_eq!(fake.texts("DEL"), [format!("DEL {key}")]);
    }

    /// The name in Rust is `plain_keys`. A session always has an id, so nothing goes to the key `msgs:default`.
    #[test]
    fn test_legacy_format_warns_and_preserves_historical_keys() {
        let logs = Logs::start();
        let store = local().key_prefix("msgs").plain_keys().build().unwrap();
        let warnings = logs.warnings();
        assert!(warnings[0].contains("old plain keys"), "{warnings:?}");
        let key = store.key_of(&Session::with_id("session-123"));
        assert_eq!(key, "msgs:session-123");
    }

    #[test]
    fn test_legacy_format_rejects_scoped_configuration() {
        refused(local().application_id("app").plain_keys(), "plain keys");
    }
}
