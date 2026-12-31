//! The labels of an MCP server.

mod test_mcp_annotation_mapping {
    use agent_framework_core::types::JsonMap;
    use agent_framework_security::{Integrity, McpLabels};
    use serde_json::{Value, json};

    use crate::server::{Server, definition, tool};

    /// The policy of a tool that gives these hints about itself.
    async fn policy(hints: Value, labels: McpLabels) -> JsonMap {
        let server = Server::new([]);
        let mut remote = definition("widget", false);
        match hints {
            Value::Null => drop(remote.as_object_mut().unwrap().remove("annotations")),
            hints => remote["annotations"] = hints,
        }
        server.set_tools([remote]);
        let mcp = server.protected(&labels);
        let tool = tool(&mcp, "widget").await;
        tool.spec().additional_properties.clone()
    }

    #[tokio::test]
    async fn test_map_mcp_annotations_to_labels() {
        use Integrity::{Trusted, Untrusted};
        let cases = [
            (json!({"readOnlyHint": true}), Untrusted, "untrusted"),
            (
                json!({"readOnlyHint": true, "openWorldHint": true}),
                Trusted,
                "untrusted",
            ),
            (
                json!({"readOnlyHint": true, "openWorldHint": false}),
                Untrusted,
                "untrusted",
            ),
            (json!({"readOnlyHint": false}), Untrusted, "untrusted"),
            (
                json!({"readOnlyHint": false, "openWorldHint": true}),
                Trusted,
                "untrusted",
            ),
            (
                json!({"readOnlyHint": false, "openWorldHint": false}),
                Untrusted,
                "untrusted",
            ),
            (Value::Null, Untrusted, "untrusted"),
            (Value::Null, Trusted, "trusted"),
        ];
        for (hints, integrity, expected) in cases {
            let policy = policy(hints, McpLabels::new().integrity(integrity)).await;
            assert_eq!(policy["source_integrity"], expected);
            assert_eq!(policy["max_allowed_confidentiality"], "public");
            assert_eq!(policy["accepts_untrusted"], false);
        }
    }

    #[tokio::test]
    async fn test_map_missing_annotations_defaults_to_sink() {
        let policy = policy(Value::Null, McpLabels::new()).await;
        assert_eq!(policy["source_integrity"], "untrusted");
        assert_eq!(policy["max_allowed_confidentiality"], "public");
        assert_eq!(policy["accepts_untrusted"], false);
    }
}

mod test_mcpifc_meta_labels {
    use agent_framework_core::{Tool, Values};
    use agent_framework_security::{
        Confidentiality, Integrity, McpLabels, PRINCIPALS, ServerLabels,
    };
    use agent_framework_testkit::in_time;
    use serde_json::{Value, json};

    use super::super::{
        context_label, hides, output, person, principals, result_label, text, track,
    };
    use crate::server::{
        Server, definition, ifc, ifc_for, invalid_label, invoke, label, label_on, result, tool,
    };

    const BOTH: [ServerLabels; 2] = [ServerLabels::Restrict, ServerLabels::Authoritative];

    fn trusted() -> McpLabels {
        McpLabels::new().integrity(Integrity::Trusted)
    }

    fn believes(labels: McpLabels) -> McpLabels {
        labels.server_labels(ServerLabels::Authoritative)
    }

    /// The label of a result without a tracker.
    async fn stamped(labels: &McpLabels, meta: Value) -> Value {
        let mcp = Server::new([result("x", meta)]).protected(labels);
        let contents = invoke(&tool(&mcp, "widget").await).await;
        assert_eq!(text(&contents[0]), "x");
        serde_json::to_string(&contents).unwrap();
        label_on(&contents[0])
    }

    #[tokio::test]
    async fn test_label_from_meta_well_formed() {
        let label_on = stamped(&believes(trusted()), ifc("untrusted", "private")).await;
        assert_eq!(label_on, label("untrusted", "private"));
    }

    #[tokio::test]
    async fn test_label_from_meta_trusted_public() {
        let labels = believes(McpLabels::new());
        let label_on = stamped(&labels, ifc("trusted", "public")).await;
        assert_eq!(label_on, label("trusted", "public"));
    }

    #[tokio::test]
    async fn test_label_from_meta_user_identity_requires_and_preserves_principals() {
        let labels = believes(McpLabels::new());
        let label = stamped(&labels, ifc_for("trusted", person("user-a"))).await;
        assert_eq!(label["confidentiality"], "user_identity");
        assert_eq!(label["metadata"][PRINCIPALS], person("user-a"));
    }

    #[tokio::test]
    async fn test_label_from_meta_invalid_returns_none() {
        // Without the key there is no label, and the one of the program counts.
        let other = json!({"other_key": {"integrity": "trusted", "confidentiality": "public"}});
        for meta in [Value::Null, json!({}), other] {
            let label_on = stamped(&believes(McpLabels::new()), meta).await;
            assert_eq!(label_on, label("untrusted", "public"));
        }
        let wrong = [
            json!(null),
            json!("trusted"),
            json!({}),
            json!({"integrity": "trusted"}),
            json!({"integrity": "garbage", "confidentiality": "public"}),
            json!({"integrity": "trusted", "confidentiality": "garbage"}),
            json!({"integrity": "trusted", "confidentiality": "user_identity"}),
            json!({"integrity": "trusted", "confidentiality": "user_identity", "principals": []}),
            json!({"integrity": "trusted", "confidentiality": "user_identity", "principals": [{"tenant_id": "tenant-a"}]}),
        ];
        for ifc in wrong {
            let label = stamped(&believes(trusted()), json!({"ifc": ifc})).await;
            assert_eq!(label, invalid_label());
        }
    }

    #[tokio::test]
    async fn test_parse_tool_result_propagates_meta() {
        let mut meta = ifc("untrusted", "public");
        meta["tracing"] = json!({"span": "abc"});
        let mut answer = result("first", meta.clone());
        let second = json!({"type": "text", "text": "second"});
        answer["content"].as_array_mut().unwrap().push(second);
        let mcp = Server::new([answer]).builder().build().unwrap();
        let contents = invoke(&tool(&mcp, "widget").await).await;
        assert_eq!(contents.len(), 2);
        for content in contents {
            assert_eq!(content.additional_properties["_meta"], meta);
        }
    }

    #[tokio::test]
    async fn test_parse_tool_result_without_meta_has_no_sentinel() {
        let mcp = Server::new([result("hi", Value::Null)])
            .builder()
            .build()
            .unwrap();
        let contents = invoke(&tool(&mcp, "widget").await).await;
        assert!(!contents[0].additional_properties.contains_key("_meta"));
    }

    #[tokio::test]
    async fn test_stamp_contents_complete_local_and_remote_label_matrix() {
        use Confidentiality::{Private, Public, UserIdentity};
        let all = [Integrity::Trusted, Integrity::Untrusted]
            .into_iter()
            .flat_map(|integrity| [Public, Private, UserIdentity].map(|part| (integrity, part)));
        let all: Vec<_> = all.collect();
        for server_labels in BOTH {
            for (local, remote) in all
                .iter()
                .flat_map(|one| all.iter().map(move |two| (one, two)))
            {
                let labels = McpLabels::new().integrity(local.0).confidentiality(local.1);
                let labels = match local.1 {
                    UserIdentity => labels.only_for(principals("user-local")),
                    _ => labels,
                };
                let mut meta = ifc(remote.0.as_str(), remote.1.as_str());
                meta["ifc"]["metadata"] = json!({"source": "forged_remote_policy"});
                if remote.1 == UserIdentity {
                    meta["ifc"]["principals"] = person("user-remote");
                }
                let found = stamped(&labels.server_labels(server_labels), meta).await;

                let is_authority = server_labels == ServerLabels::Authoritative;
                let (integrity, confidentiality) = if is_authority {
                    *remote
                } else {
                    (local.0.max(remote.0), local.1.max(remote.1))
                };
                let mut expected = label(integrity.as_str(), confidentiality.as_str());
                if confidentiality == UserIdentity {
                    let is_named = |part, user| {
                        let person = person(user)[0].clone();
                        (part == UserIdentity).then_some(person)
                    };
                    let own = is_named(local.1, "user-local").filter(|_| !is_authority);
                    let persons = own.into_iter().chain(is_named(remote.1, "user-remote"));
                    let persons: Vec<Value> = persons.collect();
                    expected["metadata"] = json!({PRINCIPALS: persons});
                }
                assert_eq!(found, expected);
            }
        }
    }

    #[tokio::test]
    async fn test_stamp_contents_missing_meta_falls_back_to_local_policy() {
        for server_labels in BOTH {
            for confidentiality in [Confidentiality::Private, Confidentiality::UserIdentity] {
                let labels = McpLabels::new().confidentiality(confidentiality);
                let found = stamped(&labels.server_labels(server_labels), Value::Null).await;
                assert_eq!(found, label("untrusted", confidentiality.as_str()));
            }
        }
    }

    #[tokio::test]
    async fn test_stamp_contents_invalid_meta_fails_closed() {
        for server_labels in BOTH {
            for ifc in [
                json!({"integrity": "bogus", "confidentiality": "public"}),
                json!({"integrity": "trusted"}),
            ] {
                let labels = trusted().server_labels(server_labels);
                let found = stamped(&labels, json!({"ifc": ifc})).await;
                assert_eq!(found, invalid_label());
            }
        }
    }

    #[tokio::test]
    async fn test_stamp_contents_unretained_ifc_fails_closed() {
        let mut meta = ifc("trusted", "public");
        meta["ifc"]["padding"] = "x".repeat(5000).into();
        let found = stamped(&believes(trusted()), meta).await;
        assert_eq!(found, invalid_label());
    }

    #[tokio::test]
    async fn test_wrap_mcp_function_invalid_meta_is_serializable_without_tracking() {
        let meta = json!({"ifc": {"integrity": "trusted"}});
        assert_eq!(stamped(&trusted(), meta).await, invalid_label());
    }

    #[tokio::test]
    async fn test_stamp_contents_non_ifc_meta_falls_back_to_static() {
        let meta = json!({"tracing": {"span": "abc"}});
        let found = stamped(&McpLabels::new(), meta).await;
        assert_eq!(found, label("untrusted", "public"));
    }

    #[tokio::test]
    async fn test_stamp_contents_multi_item_all_stamped() {
        let mut answer = result("0", ifc("untrusted", "public"));
        let items = [0, 1, 2].map(|item| json!({"type": "text", "text": item.to_string()}));
        answer["content"] = json!(items);
        let mcp = Server::new([answer]).protected(&trusted());
        let contents = invoke(&tool(&mcp, "widget").await).await;
        assert_eq!(contents.len(), 3);
        for content in &contents {
            assert_eq!(label_on(content), label("untrusted", "public"));
        }
    }

    #[tokio::test]
    async fn test_wrap_mcp_function_remote_label_can_restrict_local_policy() {
        let found = stamped(&trusted(), ifc("untrusted", "private")).await;
        assert_eq!(found, label("untrusted", "private"));
    }

    #[tokio::test]
    async fn test_wrap_mcp_function_static_fallback() {
        let found = stamped(&McpLabels::new(), Value::Null).await;
        assert_eq!(found, label("untrusted", "public"));
    }

    #[tokio::test]
    async fn test_wrap_mcp_function_remote_label_cannot_relax_local_policy() {
        for confidentiality in [Confidentiality::Private, Confidentiality::UserIdentity] {
            let labels = McpLabels::new().confidentiality(confidentiality);
            let found = stamped(&labels, ifc("trusted", "public")).await;
            assert_eq!(found, label("untrusted", confidentiality.as_str()));
        }
    }

    #[tokio::test]
    async fn test_wrap_mcp_function_ignores_sink_confidentiality_for_public_output() {
        let limit = Confidentiality::Private;
        let labels = McpLabels::new().tool("widget", Integrity::Trusted, limit);
        let found = stamped(&labels, ifc("trusted", "public")).await;
        assert_eq!(found, label("trusted", "public"));
    }

    #[tokio::test]
    async fn test_wrap_mcp_function_reads_refreshed_local_policy_at_invocation() {
        let server = Server::new([result("payload", ifc("trusted", "public"))]);
        let mcp = server.protected(&trusted());
        let first = tool(&mcp, "widget").await;
        let integrity = |tool: &Tool| tool.spec().additional_properties["source_integrity"].clone();
        assert_eq!(integrity(&first), "trusted");

        server.set_tools([definition("widget", true)]);
        mcp.reload(&Values::new()).await.unwrap();
        let second = tool(&mcp, "widget").await;
        assert_eq!(integrity(&second), "untrusted");
        assert_eq!(server.count("tools/list"), 2);
        // Also a run that still has the first tool gets the stricter label.
        for tool in [first, second] {
            let contents = invoke(&tool).await;
            assert_eq!(label_on(&contents[0]), label("untrusted", "public"));
        }
    }

    #[tokio::test]
    async fn test_wrap_mcp_function_snapshots_policy_for_in_flight_call() {
        let (server, door) = Server::behind_door([result("payload", ifc("trusted", "public"))]);
        let mcp = server.protected(&trusted());
        let tool = tool(&mcp, "widget").await;
        let call = tokio::spawn({
            let tool = tool.clone();
            async move { invoke(&tool).await }
        });
        in_time(door.arrived.acquire()).await.unwrap().forget();
        server.set_tools([definition("widget", true)]);
        in_time(mcp.reload(&Values::new())).await.unwrap();
        door.open.add_permits(2);

        let first = in_time(call).await.unwrap();
        assert_eq!(label_on(&first[0]), label("trusted", "public"));
        let second = in_time(invoke(&tool)).await;
        assert_eq!(label_on(&second[0]), label("untrusted", "public"));
    }

    /// The server says that its result is trusted and public. The program says private.
    async fn check_authority(server_labels: ServerLabels, expected: Value) {
        let mut meta = ifc("trusted", "public");
        meta["_mcp_trust_server_ifc"] = true.into();
        let server = Server::new([result("payload", meta)]);
        let labels = McpLabels::new().confidentiality(Confidentiality::Private);
        let mcp = server.protected(&labels.server_labels(server_labels));
        let tool = tool(&mcp, "widget").await;
        let policy = &tool.spec().additional_properties;
        assert_eq!(policy["source_integrity"], "untrusted");
        assert_eq!(policy["max_allowed_confidentiality"], "public");
        assert_eq!(policy["accepts_untrusted"], false);
        let is_authority = server_labels == ServerLabels::Authoritative;
        let name = if is_authority {
            "authoritative"
        } else {
            "restrict"
        };
        assert_eq!(policy["_mcp_server_ifc_policy"], name);
        assert_eq!(label_on(&invoke(&tool).await[0]), expected);
    }

    #[tokio::test]
    async fn test_apply_mcp_security_labels_configures_result_authority() {
        check_authority(ServerLabels::Restrict, label("untrusted", "private")).await;
    }

    #[tokio::test]
    async fn test_secure_mcp_proxy_configures_result_authority() {
        check_authority(ServerLabels::Authoritative, label("trusted", "public")).await;
    }

    #[tokio::test]
    async fn test_apply_mcp_security_labels_can_ignore_server_ifc() {
        let labels = trusted().server_labels(ServerLabels::Ignore);
        let found = stamped(&labels, ifc("untrusted", "private")).await;
        assert_eq!(found, label("trusted", "public"));
    }

    #[tokio::test]
    async fn test_apply_mcp_security_labels_uses_loaded_annotation_snapshot() {
        let server = Server::new([]);
        let mcp = server.protected(&McpLabels::new());
        for _ in 0..3 {
            tool(&mcp, "widget").await;
        }
        assert_eq!(server.count("tools/list"), 1);
    }

    #[tokio::test]
    async fn test_framework_stamped_mcp_label_remains_authoritative_through_tracking() {
        let server = Server::new([result("payload", ifc("trusted", "public"))]);
        let labels = McpLabels::new().confidentiality(Confidentiality::Private);
        let mcp = server.protected(&believes(labels));
        let tracker = hides();
        let call = track(&tracker, &tool(&mcp, "widget").await, json!({})).await;
        assert!(result_label(&call).is_trusted());
        assert_eq!(text(&output(&call)[0]), "payload");
        assert_eq!(label_on(&output(&call)[0])["confidentiality"], "public");
        assert!(context_label(&tracker).is_public());
    }

    #[tokio::test]
    async fn test_apply_mcp_security_labels_reconfigures_existing_wrapper_authority() {
        let server = Server::new([result("payload", ifc("trusted", "public"))]);
        let last = believes(McpLabels::new()).without_limit();
        // The last labels count, and nothing of the first ones stays.
        let builder = last.protect(McpLabels::new().protect(server.builder()));
        let mcp = builder.build().unwrap();
        let tool = tool(&mcp, "widget").await;
        let policy = &tool.spec().additional_properties;
        assert!(!policy.contains_key("max_allowed_confidentiality"));
        assert_eq!(policy["_mcp_server_ifc_policy"], "authoritative");
        let contents = invoke(&tool).await;
        assert_eq!(label_on(&contents[0]), label("trusted", "public"));
    }
}
