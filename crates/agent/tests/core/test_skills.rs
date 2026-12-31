//! `test_skills.py`: the test of a skill script that needs a whole agent. The others are in the crate `skills`.

mod test_skills_runtime_kwargs_provenance {
    use std::sync::{Arc, Mutex};

    use agent_framework_agent::ChatAgent;
    use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message, Role};
    use agent_framework_core::{BoxFuture, RunRequest, Session, ToolContext, ToolError, Values};
    use agent_framework_skills::{
        FileScriptCall, FileSkillsSource, InlineSkill, InlineSkillScript, Skill, SkillFrontmatter,
        SkillScript, SkillsProvider,
    };
    use agent_framework_testkit::{FakeClient, answer, contents, kinds, play_agent, say};
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::super::support::approvals;

    /// What one run of the script got: the arguments of the model, the values of the program, and the session.
    type Call = (Value, Value, Option<String>);

    #[derive(Clone, Default)]
    struct Calls(Arc<Mutex<Vec<Call>>>);

    impl Calls {
        fn add(&self, arguments: Value, context: &ToolContext) -> &'static str {
            let values = context.values.all_json().clone().into();
            let session = context.session.as_ref().map(|one| one.id().to_owned());
            self.0.lock().unwrap().push((arguments, values, session));
            "script completed"
        }
    }

    /// A script of the program with its own type.
    struct Custom(Calls);

    impl SkillScript for Custom {
        fn name(&self) -> &'static str {
            "test-script"
        }

        fn run<'a>(
            &'a self,
            _: &'a dyn Skill,
            arguments: Value,
            context: ToolContext,
        ) -> BoxFuture<'a, Result<Vec<Content>, ToolError>> {
            let text = self.0.add(arguments, &context);
            Box::pin(std::future::ready(Ok(vec![text.into()])))
        }
    }

    /// Python has nine kinds, because a function there can be sync or async and can ask for the context or not. Each function of Rust is
    /// async and gets the context. A function can be ready at once or wait first.
    const KINDS: [&str; 5] = [
        "inline",
        "inline that waits",
        "file",
        "file that waits",
        "custom",
    ];

    fn provider(kind: &str, calls: &Calls, folder: &TempDir) -> SkillsProvider {
        let calls = calls.clone();
        let waits = kind.ends_with("waits");
        if kind.starts_with("file") {
            let skill = folder.path().join("test-skill");
            std::fs::create_dir_all(skill.join("scripts")).unwrap();
            let text = "---\nname: test-skill\ndescription: Test\n---\nBody\n";
            std::fs::write(skill.join("SKILL.md"), text).unwrap();
            std::fs::write(skill.join("scripts/run.py"), "# The runner runs it.\n").unwrap();
            let runner = move |call: FileScriptCall| {
                let calls = calls.clone();
                async move {
                    if waits {
                        tokio::task::yield_now().await;
                    }
                    assert_eq!(call.skill.frontmatter().name(), "test-skill");
                    assert_eq!(call.script.name(), "scripts/run.py");
                    calls.add(call.arguments, &call.context)
                }
            };
            let files = FileSkillsSource::new([folder.path()]);
            return SkillsProvider::from_files(files.with_script_runner(runner));
        }
        let frontmatter = SkillFrontmatter::new("test-skill", "Test").unwrap();
        let skill = InlineSkill::new(frontmatter, "Body");
        let skill = if kind == "custom" {
            skill.with_script(Custom(calls))
        } else {
            let schema = json!({
                "type": "object",
                "properties": {"value": {"type": "integer"}},
                "required": ["value"],
            });
            let run = move |arguments: JsonMap, context: ToolContext| {
                let calls = calls.clone();
                async move {
                    if waits {
                        tokio::task::yield_now().await;
                    }
                    calls.add(arguments.into(), &context)
                }
            };
            skill.with_script(InlineSkillScript::with_schema("test-script", schema, run).unwrap())
        };
        SkillsProvider::new([skill.unwrap()])
    }

    /// One turn with a value of the program. The updates and the answer have the same parts.
    async fn turn(
        agent: &ChatAgent,
        session: &Session,
        input: Vec<Message>,
        is_streamed: bool,
    ) -> AgentResponse {
        let request = RunRequest {
            session: Some(session.clone()),
            values: Values::new().with_json("tenant_id", "host-tenant"),
            ..RunRequest::new(input)
        };
        let played = play_agent(agent, request, is_streamed).await;
        let response = played.response().clone();
        if is_streamed {
            let updates = played.updates.iter().flat_map(|update| &update.contents);
            let updates: Vec<_> = updates.collect();
            let types: Vec<_> = updates.iter().map(|one| one.type_name()).collect();
            assert_eq!(types, kinds(&response.messages));
            assert_eq!(results(updates), results(contents(&response.messages)));
        }
        response
    }

    /// The id, the text and the error of each result.
    fn results(contents: Vec<&Content>) -> Vec<(String, String, Option<String>)> {
        let results = contents.into_iter().filter_map(Content::as_function_result);
        let parts = results.map(|result| {
            let text = result.result.as_ref().map(Value::to_string);
            let error = result.exception.clone();
            (result.call_id.clone(), text.unwrap_or_default(), error)
        });
        parts.collect()
    }

    async fn dispatch(kind: &str, is_streamed: bool, approval: Option<bool>) {
        let (calls, folder) = (Calls::default(), tempfile::tempdir().unwrap());
        let mut provider = provider(kind, &calls, &folder);
        if approval.is_none() {
            provider = provider.run_without_approval();
        }
        let (script, args) = if kind.starts_with("file") {
            ("scripts/run.py", json!(["--value", "1"]))
        } else {
            ("test-script", json!({"value": 1}))
        };
        let arguments = json!({"skill_name": "test-skill", "script_name": script, "args": args});
        let call = Content::function_call("script-call", "run_skill_script", arguments.to_string());
        let client = FakeClient::new([answer(vec![call]), say("done")]);
        let agent = ChatAgent::builder(client.clone()).provider(provider);
        let agent = agent.build().unwrap();
        let session = Session::new();

        let input = vec![Message::user("Run the script")];
        let mut response = turn(&agent, &session, input, is_streamed).await;
        if let Some(is_yes) = approval {
            assert_eq!(calls.0.lock().unwrap().len(), 0);
            assert_eq!(client.calls(), 1);
            let answers = approvals(&response, is_yes);
            assert_eq!(answers.len(), 1);
            let input = vec![Message::new(Role::USER, answers)];
            response = turn(&agent, &session, input, is_streamed).await;
        }

        let results = results(contents(&response.messages));
        let [(call_id, text, error)] = &results[..] else {
            panic!("one result: {results:?}");
        };
        assert_eq!((call_id.as_str(), client.calls()), ("script-call", 2));
        let is_run = approval != Some(false);
        assert_eq!(text.contains("script completed"), is_run, "{text}");
        let mut expected = Vec::new();
        if is_run {
            assert_eq!(*error, None);
            let values = json!({"tenant_id": "host-tenant"});
            expected.push((args, values, Some(session.id().to_owned())));
        }
        assert_eq!(*calls.0.lock().unwrap(), expected);

        // The model sees one call and its result, and nothing of the question.
        let request = client.requests().pop().unwrap();
        let kinds = kinds(request.messages.visible());
        let count = |name: &str| kinds.iter().filter(|kind| **kind == name).count();
        assert_eq!((count("function_call"), count("function_result")), (1, 1));
        assert!(
            !kinds
                .iter()
                .any(|kind| kind.starts_with("function_approval_"))
        );
    }

    #[tokio::test]
    async fn test_context_dispatch_preserves_execution_and_approval() {
        for kind in KINDS {
            for is_streamed in [false, true] {
                for approval in [None, Some(true), Some(false)] {
                    dispatch(kind, is_streamed, approval).await;
                }
            }
        }
    }
}
