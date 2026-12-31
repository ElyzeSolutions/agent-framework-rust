//! `core/tests/core/test_mcp_skills.py`: the tests about security labels. The others are with the crate `mcp`.

mod test_mcp_skills_ifc {
    use std::sync::Arc;

    use agent_framework_core::types::Content;
    use agent_framework_core::{BoxFuture, ContextProvider as _, Tool, ToolContext, Turn};
    use agent_framework_mcp::{
        LinkSetup, McpConnector, McpError, McpLink, McpServer, McpSkillsSource, Target,
    };
    use agent_framework_security::{LabelTracker, McpLabels, ServerLabels};
    use agent_framework_skills::{
        InMemorySkillsSource, InlineSkill, InlineSkillResource, Skill, SkillFrontmatter,
        SkillsProvider, SkillsSource, SkillsSourceContext,
    };
    use agent_framework_testkit::in_time;
    use serde_json::{Value, json};

    use crate::server::{Server, ifc, invalid_label, invoke_in, label, label_on};
    use crate::test_security::{call, context_label, output, run, text};

    const INDEX: &str = "skill://index.json";
    const SKILL: &str = "skill://unit-converter/SKILL.md";
    const ARCHIVE: &str = "skill://archives/packaged-skill.zip";
    const TEXT: &str = "# Unit Converter\n\nBody content here.\n";
    /// A ZIP file with a `SKILL.md` and `references/private.md`.
    const ZIP: &str = "UEsDBBQAAAAAAAAAIVysmrGMewAAAHsAAAAIAAAAU0tJTEwubWQtLS0KbmFtZTogcGFja2FnZWQtc2tpbGwKZGVzY3JpcHRpb246IEEgc2tpbGwgZGVsaXZlcmVkIGFzIGFuIGFyY2hpdmUuCi0tLQojIFBhY2thZ2VkIFNraWxsCgpJbnN0cnVjdGlvbnMgZnJvbSBhbiBhcmNoaXZlLgpQSwMEFAAAAAAAAAAhXPH9KXkYAAAAGAAAABUAAAByZWZlcmVuY2VzL3ByaXZhdGUubWRwcml2YXRlIGFyY2hpdmUgcmVzb3VyY2VQSwECFAMUAAAAAAAAACFcrJqxjHsAAAB7AAAACAAAAAAAAAAAAAAAgAEAAAAAU0tJTEwubWRQSwECFAMUAAAAAAAAACFc8f0peRgAAAAYAAAAFQAAAAAAAAAAAAAAgAGhAAAAcmVmZXJlbmNlcy9wcml2YXRlLm1kUEsFBgAAAAACAAIAeQAAAOwAAAAAAA==";

    fn file(text: &str, meta: Value) -> Value {
        let mut answer = json!({"contents": [{"uri": "skill://test", "text": text}]});
        if !meta.is_null() {
            answer["_meta"] = meta;
        }
        answer
    }

    fn index(name: &str, kind: &str, url: &str, meta: Value) -> Value {
        let entry = json!({"name": name, "type": kind, "description": "A skill.", "url": url});
        file(&json!({"skills": [entry]}).to_string(), meta)
    }

    fn with_index(server: Server) -> Server {
        let index = index("unit-converter", "skill-md", SKILL, Value::Null);
        server.with_file(INDEX, index)
    }

    fn private() -> Value {
        ifc("trusted", "private")
    }

    fn believed() -> McpLabels {
        McpLabels::new().server_labels(ServerLabels::Authoritative)
    }

    /// The settings of a server, and the label of a result that the server calls trusted and private.
    fn cases() -> [(ServerLabels, Value); 3] {
        [
            (ServerLabels::Ignore, label("untrusted", "public")),
            (ServerLabels::Restrict, label("untrusted", "private")),
            (ServerLabels::Authoritative, label("trusted", "private")),
        ]
    }

    /// The tools of a run with the skills of a source.
    async fn tools_of(source: impl SkillsSource + 'static) -> Vec<Tool> {
        let mut turn = Turn::default();
        let provider = SkillsProvider::from_source(source);
        provider.before_run(&mut turn).await.unwrap();
        turn.tools
    }

    async fn tools(server: &Server, labels: &McpLabels) -> Vec<Tool> {
        tools_of(McpSkillsSource::new(server.protected(labels))).await
    }

    fn find<'a>(tools: &'a [Tool], name: &str) -> &'a Tool {
        tools.iter().find(|tool| tool.name() == name).unwrap()
    }

    async fn load(tools: &[Tool], name: &str) -> Content {
        let arguments = json!({"skill_name": name});
        let tool = find(tools, "load_skill");
        let contents = invoke_in(tool, arguments, ToolContext::default());
        contents.await.unwrap().remove(0)
    }

    async fn read(tools: &[Tool], skill: &str, resource: &str) -> Content {
        let arguments = json!({"skill_name": skill, "resource_name": resource});
        let tool = find(tools, "read_skill_resource");
        let contents = invoke_in(tool, arguments, ToolContext::default());
        contents.await.unwrap().remove(0)
    }

    /// Runs a tool of the skills behind a tracker.
    async fn tracked(tracker: &Arc<LabelTracker>, tool: &Tool, arguments: Value) -> Content {
        let mut call = call(tool, arguments);
        run(&[Arc::clone(tracker) as _], &mut call).await.unwrap();
        output(&call)[0].clone()
    }

    /// Nobody is there.
    struct Closed;

    impl McpConnector for Closed {
        fn target(&self) -> &Target {
            &Target::Other
        }

        fn connect(&self, _: LinkSetup) -> BoxFuture<'_, Result<Arc<dyn McpLink>, McpError>> {
            Box::pin(std::future::ready(Err(McpError::rpc(
                -1,
                "nobody is there",
            ))))
        }
    }

    /// A server connects when somebody needs it. Without a connection there are no skills, and not an empty list.
    #[tokio::test]
    async fn test_proxy_source_requires_an_active_connection() {
        let server = McpServer::from_connector("skills", Arc::new(Closed));
        let server = McpLabels::new().protect(server).build().unwrap();
        let source = McpSkillsSource::new(server);
        let skills = source.skills(&SkillsSourceContext::default()).await;
        assert!(skills.is_err());
    }

    #[tokio::test]
    async fn test_proxy_source_follows_replaced_connection() {
        let server = with_index(Server::default());
        let mcp: McpServer = server.protected(&McpLabels::new());
        let source = McpSkillsSource::new(mcp.clone());
        let skills = source
            .skills(&SkillsSourceContext::default())
            .await
            .unwrap();
        mcp.close().await;
        server.remove_file(INDEX);
        let server = server.with_file(SKILL, file("# New\nnew body", private()));
        let tools = tools_of(InMemorySkillsSource::new(skills)).await;
        let content = load(&tools, "unit-converter").await;
        assert_eq!(text(&content), "# New\nnew body");
        assert_eq!(label_on(&content), label("untrusted", "private"));
        assert_eq!(server.read_files(), [INDEX, SKILL]);
    }

    #[tokio::test]
    async fn test_skill_md_ifc_applies_to_load_and_cached_load() {
        for (server_labels, expected) in cases() {
            let server = with_index(Server::default()).with_file(SKILL, file(TEXT, private()));
            let labels = McpLabels::new().server_labels(server_labels);
            let tools = tools(&server, &labels).await;
            for _ in 0..2 {
                let content = load(&tools, "unit-converter").await;
                assert_eq!(text(&content), TEXT);
                assert_eq!(label_on(&content), expected);
            }
            assert_eq!(server.read_files(), [INDEX, SKILL]);

            // The same behind a tracker. It takes the word of the server only when the program does.
            let tracker = Arc::new(LabelTracker::new().show_untrusted());
            let arguments = json!({"skill_name": "unit-converter"});
            let content = tracked(&tracker, find(&tools, "load_skill"), arguments).await;
            let label = label_on(&content);
            assert_eq!(label["integrity"], expected["integrity"]);
            assert_eq!(label["confidentiality"], expected["confidentiality"]);
        }
    }

    #[tokio::test]
    async fn test_skill_adapter_runs_after_custom_result_parser() {
        let server = with_index(Server::default()).with_file(SKILL, file(TEXT, private()));
        let tools = tools(&server, &McpLabels::new()).await;
        let tracker = Arc::new(LabelTracker::new().show_untrusted());
        let changes =
            agent_framework_core::from_fn(|call: &mut agent_framework_core::ToolCall, next| {
                Box::pin(async move {
                    next.run(call).await?;
                    call.output = Some(vec![Content::text("projected instructions")]);
                    Ok(())
                })
            });
        let arguments = json!({"skill_name": "unit-converter"});
        let mut call = call(find(&tools, "load_skill"), arguments);
        let chain = [Arc::clone(&tracker) as _, Arc::new(changes) as _];
        run(&chain, &mut call).await.unwrap();
        let content = &output(&call)[0];
        assert_eq!(text(content), "projected instructions");
        assert_eq!(label_on(content)["confidentiality"], "private");
        assert!(!context_label(&tracker).is_public());
    }

    const CHECKLIST: &str = "skill://unit-converter/references/checklist.md";

    #[tokio::test]
    async fn test_sibling_resource_ifc_applies_to_read_resource() {
        for (server_labels, expected) in cases() {
            let answer = file("private checklist", private());
            let server = with_index(Server::default()).with_file(CHECKLIST, answer);
            let labels = McpLabels::new().server_labels(server_labels);
            let tools = tools(&server, &labels).await;
            let content = read(&tools, "unit-converter", "references/checklist.md").await;
            assert_eq!(text(&content), "private checklist");
            assert_eq!(label_on(&content), expected);
        }
    }

    #[tokio::test]
    async fn test_sibling_resource_does_not_inherit_cached_skill_adapter() {
        let server = with_index(Server::default())
            .with_file(SKILL, file(TEXT, private()))
            .with_file(CHECKLIST, file("public resource", Value::Null));
        let tools = tools(&server, &believed()).await;
        let manifest = load(&tools, "unit-converter").await;
        let resource = read(&tools, "unit-converter", "references/checklist.md").await;
        assert_eq!(label_on(&manifest), label("trusted", "private"));
        assert_eq!(label_on(&resource), label("untrusted", "public"));
    }

    #[tokio::test]
    async fn test_archive_ifc_applies_to_manifest_and_extracted_resource() {
        for (server_labels, expected) in cases() {
            let blob = json!({"uri": ARCHIVE, "blob": ZIP, "mimeType": "application/zip"});
            let archive = json!({"contents": [blob], "_meta": private()});
            let index = index("packaged-skill", "archive", ARCHIVE, Value::Null);
            let server = Server::default().with_file(INDEX, index);
            let server = server.with_file(ARCHIVE, archive);
            let labels = McpLabels::new().server_labels(server_labels);
            let tools = tools(&server, &labels).await;
            let manifest = load(&tools, "packaged-skill").await;
            let resource = read(&tools, "packaged-skill", "references/private.md").await;
            assert!(text(&manifest).contains("Instructions from an archive."));
            assert_eq!(text(&resource), "private archive resource");
            assert_eq!(label_on(&manifest), expected);
            assert_eq!(label_on(&resource), expected);
        }
    }

    #[tokio::test]
    async fn test_index_ifc_is_not_inherited_by_skill_md() {
        let index = index("unit-converter", "skill-md", SKILL, private());
        let server = Server::default().with_file(INDEX, index);
        let server = server.with_file(SKILL, file(TEXT, Value::Null));
        let tools = tools(&server, &believed()).await;
        let content = load(&tools, "unit-converter").await;
        assert_eq!(text(&content), TEXT);
        assert_eq!(label_on(&content), label("untrusted", "public"));
    }

    #[tokio::test]
    async fn test_invalid_ifc_fails_closed() {
        let mut large = private();
        large["ifc"]["padding"] = "x".repeat(5000).into();
        for meta in [json!({"ifc": {"integrity": "trusted"}}), large] {
            for labels in [McpLabels::new(), believed()] {
                let answer = file(TEXT, meta.clone());
                let server = with_index(Server::default()).with_file(SKILL, answer);
                let tools = tools(&server, &labels).await;
                let content = load(&tools, "unit-converter").await;
                assert_eq!(label_on(&content), invalid_label());
            }
        }
    }

    /// Two calls of one tool share nothing, also when the first one fails behind the server.
    #[tokio::test]
    async fn test_adapter_does_not_leak_after_result_parser_error() {
        let answer = file("private resource", private());
        let server = with_index(Server::default()).with_file(CHECKLIST, answer);
        let source = McpSkillsSource::new(server.protected(&believed()));
        let skills = source.skills(&SkillsSourceContext::default()).await;
        let mut skills = skills.unwrap();
        let facts = SkillFrontmatter::new("inline-skill", "Inline test skill.").unwrap();
        let resource = InlineSkillResource::text("reference.md", "inline resource").unwrap();
        let inline = InlineSkill::new(facts, "Inline instructions.");
        let inline: Arc<dyn Skill> = Arc::new(inline.with_resource(resource).unwrap());
        skills.push(inline);
        let tools = tools_of(InMemorySkillsSource::new(skills)).await;
        let tool = find(&tools, "read_skill_resource");

        let tracker = Arc::new(
            LabelTracker::new().default_integrity(agent_framework_security::Integrity::Trusted),
        );
        let arguments =
            json!({"skill_name": "unit-converter", "resource_name": "references/checklist.md"});
        let mut call = call(tool, arguments);
        let chain = [
            Arc::clone(&tracker) as _,
            Arc::new(crate::test_mcp::rejects()) as _,
        ];
        let error = crate::test_mcp::fails(&chain, &mut call).await;
        assert!(error.contains("private resource"));
        assert!(!context_label(&tracker).is_public());

        let tracker = Arc::new(
            LabelTracker::new().default_integrity(agent_framework_security::Integrity::Trusted),
        );
        let arguments = json!({"skill_name": "inline-skill", "resource_name": "reference.md"});
        let content = tracked(&tracker, tool, arguments).await;
        assert_eq!(text(&content), "inline resource");
        assert_eq!(label_on(&content)["confidentiality"], "public");
        let plain = read(&tools, "inline-skill", "reference.md").await;
        assert!(!plain.additional_properties.contains_key("security_label"));
    }

    #[tokio::test]
    async fn test_concurrent_resource_reads_keep_adapters_isolated() {
        let (server, door) = Server::behind_door([]);
        let first = "skill://unit-converter/references/first.md";
        let second = "skill://unit-converter/references/second.md";
        let server = with_index(server)
            .with_file(first, file("first", private()))
            .with_file(second, file("second", ifc("untrusted", "public")));
        let tools = tools(&server, &believed()).await;
        let open = async {
            door.arrived.acquire_many(2).await.unwrap().forget();
            door.open.add_permits(2);
        };
        let (first, second, ()) = in_time(async {
            tokio::join!(
                read(&tools, "unit-converter", "references/first.md"),
                read(&tools, "unit-converter", "references/second.md"),
                open
            )
        })
        .await;
        assert_eq!(text(&first), "first");
        assert_eq!(text(&second), "second");
        assert_eq!(label_on(&first), label("trusted", "private"));
        assert_eq!(label_on(&second), label("untrusted", "public"));
    }
}
