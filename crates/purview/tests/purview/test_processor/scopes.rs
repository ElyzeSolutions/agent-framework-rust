//! Which scopes count, and what the program does with them.

mod test_scoped_content_processor {
    use agent_framework_core::types::Message;
    use agent_framework_purview::{MemoryCache, PurviewProcessor};
    use agent_framework_purview::{PurviewCache as _, PurviewFailure, PurviewLocationType};
    use agent_framework_testkit::HttpReply;
    use http::StatusCode;
    use serde_json::{Value, json};

    use crate::support::{
        ACTIVITIES, APPLICATION, Answers, Graph, PROCESS, SCOPES, TENANT, URL, USER,
        one_after_another, person, scope, settings, settings_at, status, upload, warm,
    };

    const INLINE: &str = "evaluateInline";
    const OFFLINE: &str = "evaluateOffline";

    fn block() -> Value {
        json!([{"action": "blockAccess"}])
    }

    /// Whether a scope for `given` is for an application at `own`.
    async fn applies(own: &str, given: &str) -> bool {
        let graph = Graph::with_scopes(&json!([scope(URL, given, INLINE, &block())]));
        let settings = settings_at(PurviewLocationType::Uri, own);
        is_blocked(&graph, &graph.processor(&person(USER), settings)).await
    }

    /// The decision with scopes that are in the cache already.
    async fn is_blocked(graph: &Graph, processor: &PurviewProcessor) -> bool {
        warm(processor).await;
        let verdict = upload(processor, &[Message::user("x")]).await.unwrap();
        processor.finish().await;
        assert_eq!(graph.count(SCOPES), 1);
        verdict.is_blocked
    }

    async fn is_blocked_by(scopes: &Value) -> (bool, Graph) {
        let graph = Graph::with_scopes(scopes);
        let processor = graph.processor(&person(USER), settings());
        (is_blocked(&graph, &processor).await, graph)
    }

    #[tokio::test]
    async fn test_check_applicable_scopes_no_scopes() {
        let (is_blocked, graph) = is_blocked_by(&Value::Null).await;
        assert!(!is_blocked);
        assert_eq!((graph.count(PROCESS), graph.count(ACTIVITIES)), (1, 2));
    }

    #[tokio::test]
    async fn test_check_applicable_scopes_with_block_action() {
        let actions = json!([{"action": "blockAccess", "restrictionAction": "block"}]);
        let scopes = json!([scope(APPLICATION, "app-id", INLINE, &actions)]);
        assert!(is_blocked_by(&scopes).await.0);
    }

    #[tokio::test]
    async fn test_check_applicable_scopes_matches_location_case_insensitively() {
        let id = "a1b2c3d4-e5f6-4a5b-8c9d-0e1f2a3b4c5d";
        let graph = Graph::with_scopes(&json!([scope(APPLICATION, id, INLINE, &block())]));
        let settings = settings_at(PurviewLocationType::Application, &id.to_uppercase());
        let processor = graph.processor(&person(USER), settings);
        assert!(is_blocked(&graph, &processor).await);
    }

    #[tokio::test]
    async fn test_check_applicable_scopes_matches_url_location_host_case_insensitively() {
        let own = "HTTPS://Contoso.com/sites/marketing";
        assert!(applies(own, "https://contoso.com/sites/marketing").await);
    }

    #[tokio::test]
    async fn test_check_applicable_scopes_treats_url_location_path_as_case_sensitive() {
        let own = "https://contoso.com/sites/Marketing";
        assert!(!applies(own, "https://contoso.com/sites/marketing").await);
    }

    #[tokio::test]
    async fn test_check_applicable_scopes_treats_url_location_query_as_case_sensitive() {
        let own = "https://contoso.com?label=Secret";
        assert!(!applies(own, "https://contoso.com?label=secret").await);
    }

    #[tokio::test]
    async fn test_check_applicable_scopes_treats_url_location_fragment_as_case_sensitive() {
        assert!(!applies("https://contoso.com#Section", "https://contoso.com#section").await);
    }

    #[tokio::test]
    async fn test_check_applicable_scopes_treats_url_location_userinfo_as_case_sensitive() {
        let own = "https://alice:SecretPass@contoso.com/docs";
        assert!(!applies(own, "https://alice:secretpass@contoso.com/docs").await);
    }

    /// Both the service and the scopes can forbid a content.
    #[tokio::test]
    async fn test_combine_policy_actions() {
        let other = json!([{"action": "other", "restrictionAction": "other"}]);
        for (from_service, from_scopes, expected) in [
            (&other, &other, false),
            (&other, &block(), true),
            (&block(), &other, true),
        ] {
            let scopes = json!({"value": [scope(APPLICATION, "app-id", INLINE, from_scopes)]});
            let quiet = HttpReply::json(&json!({}));
            let loud = HttpReply::json(&json!({"policyActions": from_service}));
            let graph = Graph::new(Answers {
                process: one_after_another(vec![quiet, loud]),
                scopes: HttpReply::json(&scopes),
                ..Answers::default()
            });
            let processor = graph.processor(&person(USER), settings());
            assert_eq!(is_blocked(&graph, &processor).await, expected);
        }
    }

    #[tokio::test]
    async fn test_combine_policy_actions_preserves_restriction_only_actions() {
        let actions = json!([
            {"action": "other", "restrictionAction": "other"},
            {"restrictionAction": "block"},
        ]);
        let scopes = json!([scope(APPLICATION, "app-id", INLINE, &actions)]);
        assert!(is_blocked_by(&scopes).await.0);
    }

    #[tokio::test]
    async fn test_process_with_scopes_calls_client_methods() {
        let graph = Graph::new(Answers::default());
        let processor = graph.processor(&person(USER), settings());
        upload(&processor, &[Message::user("x")]).await.unwrap();
        let request = graph.requests(PROCESS).remove(0);
        assert_eq!(request.headers["prefer"], INLINE);
        assert_eq!(graph.count(SCOPES), 0, "the scopes come in the background");

        processor.finish().await;
        assert_eq!(
            (
                graph.count(PROCESS),
                graph.count(SCOPES),
                graph.count(ACTIVITIES)
            ),
            (1, 1, 1)
        );
    }

    #[tokio::test]
    async fn test_process_with_scopes_evaluates_unknown_execution_mode_inline() {
        for mode in [
            json!("unknownFutureValue"),
            json!("somethingNew"),
            Value::Null,
        ] {
            let mut one = scope(APPLICATION, "app-id", INLINE, &json!([]));
            one["executionMode"] = mode;
            let (_, graph) = is_blocked_by(&json!([one])).await;
            let request = graph.requests(PROCESS).remove(1);
            assert_eq!(request.headers["prefer"], INLINE);
            assert_eq!(request.headers["if-none-match"], "scope-123");
        }
    }

    #[tokio::test]
    async fn test_process_with_scopes_reports_block_action_on_offline_scope() {
        let actions = json!([{"action": "restrictAccess", "restrictionAction": "block"}]);
        let scopes = json!([scope(APPLICATION, "app-id", OFFLINE, &actions)]);
        let (is_blocked, graph) = is_blocked_by(&scopes).await;
        assert!(is_blocked);
        let request = graph.requests(PROCESS).remove(1);
        assert_eq!(request.headers.get("prefer"), None);
    }

    #[tokio::test]
    async fn test_process_with_scopes_ignores_non_blocking_restriction_on_offline_scope() {
        let actions = json!([{"action": "restrictAccess", "restrictionAction": "other"}]);
        let scopes = json!([scope(APPLICATION, "app-id", OFFLINE, &actions)]);
        assert!(!is_blocked_by(&scopes).await.0);
    }

    #[tokio::test]
    async fn test_process_with_scopes_preserves_restriction_only_policy_actions() {
        let actions = json!({"policyActions": [{"restrictionAction": "block"}]});
        let graph = Graph::new(Answers {
            process: HttpReply::json(&actions),
            ..Answers::default()
        });
        let processor = graph.processor(&person(USER), settings());
        let verdict = upload(&processor, &[Message::user("x")]).await.unwrap();
        assert!(verdict.is_blocked);
    }

    #[tokio::test]
    async fn test_process_with_cached_scopes_preserves_restriction_only_policy_actions() {
        let actions = json!([{"restrictionAction": "block"}]);
        let scopes = json!([scope(APPLICATION, "app-id", INLINE, &actions)]);
        assert!(is_blocked_by(&scopes).await.0);
    }

    #[tokio::test]
    async fn test_process_with_scopes_ignores_unexpected_cached_value_type() {
        /// Has the same wrong value for each key of scopes.
        struct Corrupt;

        impl agent_framework_purview::PurviewCache for Corrupt {
            fn get<'a>(
                &'a self,
                key: &'a str,
            ) -> agent_framework_core::BoxFuture<
                'a,
                agent_framework_core::types::Result<Option<Value>>,
            > {
                let value = key.contains("scopes").then(|| json!("corrupt-value"));
                Box::pin(async { Ok(value) })
            }

            fn set<'a>(
                &'a self,
                _: &'a str,
                _: Value,
                _: std::time::Duration,
            ) -> agent_framework_core::BoxFuture<'a, agent_framework_core::types::Result<()>>
            {
                Box::pin(async { Ok(()) })
            }

            fn remove<'a>(
                &'a self,
                _: &'a str,
            ) -> agent_framework_core::BoxFuture<'a, agent_framework_core::types::Result<()>>
            {
                Box::pin(async { Ok(()) })
            }
        }

        let graph = Graph::new(Answers::default());
        let processor = graph
            .processor(&person(USER), settings())
            .with_cache(Corrupt);
        upload(&processor, &[Message::user("x")]).await.unwrap();
        processor.finish().await;
        assert_eq!((graph.count(PROCESS), graph.count(SCOPES)), (1, 1));
    }

    #[tokio::test]
    async fn test_process_with_scopes_uses_tenant_payment_exception_cache() {
        let graph = Graph::new(Answers::default());
        let cache = MemoryCache::new(1000);
        let key = format!("purview:payment_required:{TENANT}");
        let hour = std::time::Duration::from_hours(1);
        cache
            .set(&key, json!("Payment required"), hour)
            .await
            .unwrap();
        let processor = graph.processor(&person(USER), settings()).with_cache(cache);
        let error = upload(&processor, &[Message::user("x")]).await.unwrap_err();
        assert_eq!(
            PurviewFailure::of(&error),
            Some(PurviewFailure::PaymentRequired)
        );
        assert_eq!(graph.0.paths(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn test_process_content_background_retries_on_modified_state() {
        let same = HttpReply::json(&json!({"protectionScopeState": "notModified"}));
        let modified = HttpReply::json(&json!({"protectionScopeState": "modified"}));
        let scopes = json!([scope(APPLICATION, "app-id", OFFLINE, &json!([]))]);
        let graph = Graph::new(Answers {
            process: one_after_another(vec![same.clone(), modified, same]),
            scopes: HttpReply::json(&json!({"scopeIdentifier": "etag-1", "value": scopes})),
            ..Answers::default()
        });
        let processor = graph.processor(&person(USER), settings());
        assert!(!is_blocked(&graph, &processor).await);
        assert_eq!(
            graph.count(PROCESS),
            3,
            "one message warms, and the other one goes twice"
        );

        upload(&processor, &[Message::user("x")]).await.unwrap();
        processor.finish().await;
        assert_eq!(
            graph.count(SCOPES),
            2,
            "the old scopes are not in the cache any more"
        );
    }

    #[tokio::test]
    async fn test_background_scope_refresh_caches_payment_required() {
        let graph = Graph::new(Answers {
            scopes: status(StatusCode::PAYMENT_REQUIRED),
            ..Answers::default()
        });
        let cache = std::sync::Arc::new(MemoryCache::new(1000));
        let processor = graph.processor(&person(USER), settings());
        let processor = processor.with_cache(std::sync::Arc::clone(&cache));
        warm(&processor).await;
        let key = format!("purview:payment_required:{TENANT}");
        let kept = cache.get(&key).await.unwrap();
        assert_eq!(kept, Some(json!("Payment required 402.")));
    }

    #[tokio::test]
    async fn test_process_content_sends_activities_when_not_applicable() {
        let (is_blocked, graph) = is_blocked_by(&json!([])).await;
        assert!(!is_blocked);
        assert_eq!(graph.count(PROCESS), 1, "only the first message");
        assert_eq!(graph.count(ACTIVITIES), 2);
    }

    #[tokio::test]
    async fn test_process_content_handles_activities_error() {
        for activities in [
            HttpReply::json(&json!({"error": {"code": "x", "message": "Test error message"}})),
            status(StatusCode::INTERNAL_SERVER_ERROR),
        ] {
            let graph = Graph::new(Answers {
                activities,
                ..Answers::default()
            });
            let processor = graph.processor(&person(USER), settings());
            assert!(!is_blocked(&graph, &processor).await);
            assert_eq!(graph.count(ACTIVITIES), 2);
        }
    }
}
