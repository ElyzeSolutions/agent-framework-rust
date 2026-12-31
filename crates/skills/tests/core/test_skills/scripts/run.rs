mod test_skill_script_run {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::types::{Content, JsonMap};
    use agent_framework_core::{BoxFuture, ToolContext, ToolError};
    use agent_framework_skills::{InlineSkillScript, Skill, SkillScript};
    use schemars::JsonSchema;
    use serde::Deserialize;
    use serde_json::{Value, json};

    use super::super::super::support::{host, my_skill, ready_with, run, said, skill};

    #[derive(Deserialize, JsonSchema)]
    struct Name {
        name: String,
    }

    type Call = (String, Value, Value);

    /// A script of its own type, without a schema.
    struct Plain {
        calls: Arc<Mutex<Vec<Call>>>,
        result: Value,
    }

    impl SkillScript for Plain {
        fn name(&self) -> &'static str {
            "plain"
        }

        fn run<'a>(
            &'a self,
            skill: &'a dyn Skill,
            arguments: Value,
            context: ToolContext,
        ) -> BoxFuture<'a, Result<Vec<Content>, ToolError>> {
            let skill = skill.frontmatter().name().to_owned();
            let values = Value::Object(context.values.all_json().clone());
            self.calls.lock().unwrap().push((skill, arguments, values));
            let text = Content::text(self.result.to_string());
            Box::pin(std::future::ready(Ok(vec![text])))
        }
    }

    #[tokio::test]
    async fn test_provider_delegates_to_unannotated_run() {
        let cases = [
            (Value::Null, Value::Null, json!({})),
            (json!({"value": 1}), json!(7), json!({"user_id": "host"})),
            (
                json!(["--value", "1"]),
                json!({"completed": true}),
                json!({"user_id": "host"}),
            ),
        ];
        for (arguments, result, values) in cases {
            let calls = Arc::default();
            let script = Plain {
                calls: Arc::clone(&calls),
                result: result.clone(),
            };
            let ready = ready_with(my_skill().with_script(script).unwrap()).await;
            let output = ready
                .run_as("my-skill", "plain", arguments.clone(), values.clone())
                .await;
            assert_eq!(said(output), result.to_string());
            let expected = [("my-skill".to_owned(), arguments, values)];
            assert_eq!(*calls.lock().unwrap(), expected);
        }
    }

    #[tokio::test]
    async fn test_run_code_defined_sync() {
        let greet = |name: Name| std::future::ready(format!("hello {}", name.name));
        let script = InlineSkillScript::new("greet", greet).unwrap();
        let output = run(&script, json!({"name": "Alice"})).await;
        assert_eq!(said(output), "hello Alice");
    }

    #[tokio::test]
    async fn test_run_code_defined_async() {
        let greet = async |name: Name| {
            tokio::task::yield_now().await;
            format!("async {}", name.name)
        };
        let script = InlineSkillScript::new("greet", greet).unwrap();
        let output = run(&script, json!({"name": "Bob"})).await;
        assert_eq!(said(output), "async Bob");
    }

    #[tokio::test]
    async fn test_run_code_defined_with_kwargs() {
        let both = async |arguments: JsonMap, context: ToolContext| {
            let mut all = arguments;
            all.extend(context.values.all_json().clone());
            Value::Object(all)
        };
        let schema = json!({"type": "object", "properties": {"x": {"type": "integer"}}});
        let script = InlineSkillScript::with_schema("f", schema, both).unwrap();
        let owner = skill("s", "d", "c");
        let context = host(json!({"extra": "val"}));
        let output = script.run(&owner, json!({"x": 1}), context).await;
        let read: Value = serde_json::from_str(&said(output)).unwrap();
        assert_eq!(read, json!({"x": 1, "extra": "val"}));
    }

    #[tokio::test]
    async fn test_run_code_defined_no_args() {
        let script = InlineSkillScript::without_arguments("f", async |_| json!(42)).unwrap();
        assert_eq!(said(run(&script, Value::Null).await), "42");
    }
}
