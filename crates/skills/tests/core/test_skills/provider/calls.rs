//! The tool that runs a script.

mod test_skills_provider_factories {
    use std::io::Error as IoError;
    use std::sync::{Arc, Mutex};

    use agent_framework_core::types::{Content, Error, JsonMap};
    use agent_framework_core::{BoxFuture, Json, Session, ToolContext, ToolError};
    use agent_framework_skills::{InlineSkillScript, RUN_SKILL_SCRIPT, Skill, SkillScript};
    use schemars::JsonSchema;
    use serde::Deserialize;
    use serde_json::{Value, json};

    use super::super::super::support::{Ready, failed, host, my_skill, ready_with, said, says};
    use crate::logs::logs_of;

    /// The skill with one script.
    async fn with(script: impl SkillScript + 'static) -> Ready {
        ready_with(my_skill().with_script(script).unwrap()).await
    }

    /// The value of the program with this name.
    fn value(context: &ToolContext, name: &str) -> String {
        let value = context.values.json(name).and_then(Value::as_str);
        value.unwrap_or("none").to_owned()
    }

    #[derive(Deserialize, JsonSchema)]
    struct Key {
        #[serde(default)]
        key: String,
    }

    #[derive(Deserialize, JsonSchema)]
    struct Name {
        name: String,
    }

    #[tokio::test]
    async fn test_code_script_runs_directly() {
        let execute = async |key: Key| format!("executed: {}", key.key);
        let ready = with(InlineSkillScript::new("s1", execute).unwrap()).await;
        let output = ready.run("my-skill", "s1", json!({"key": "hello"})).await;
        assert_eq!(said(output), "executed: hello");
    }

    #[tokio::test]
    async fn test_async_code_script_runs_directly() {
        #[derive(Deserialize, JsonSchema)]
        struct Number {
            #[serde(default)]
            x: i64,
        }
        let script = InlineSkillScript::new("s1", async |number: Number| {
            tokio::task::yield_now().await;
            format!("async: {}", number.x)
        });
        let ready = with(script.unwrap()).await;
        let output = ready.run("my-skill", "s1", json!({"x": 42})).await;
        assert_eq!(said(output), "async: 42");
    }

    #[tokio::test]
    async fn test_code_script_returns_object() {
        let object = async |_| Json(json!({"status": "ok", "value": 42}));
        let ready = with(InlineSkillScript::without_arguments("s1", object).unwrap()).await;
        let text = said(ready.run("my-skill", "s1", Value::Null).await);
        let read: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(read, json!({"status": "ok", "value": 42}));
    }

    #[tokio::test]
    async fn test_code_script_returns_none() {
        let ready = with(InlineSkillScript::without_arguments("s1", async |_| ()).unwrap()).await;
        assert_eq!(said(ready.run("my-skill", "s1", Value::Null).await), "");
    }

    #[tokio::test]
    async fn test_run_skill_script_sync_with_kwargs() {
        let greet = |name: Name, context: ToolContext| {
            let user = value(&context, "user_id");
            std::future::ready(format!("Hello {} (user={user})", name.name))
        };
        let ready = with(InlineSkillScript::with_context("greet", greet).unwrap()).await;
        let values = json!({"user_id": "u42"});
        let output = ready.run_as("my-skill", "greet", json!({"name": "Alice"}), values);
        assert_eq!(said(output.await), "Hello Alice (user=u42)");
    }

    #[tokio::test]
    async fn test_run_skill_script_async_with_kwargs() {
        let fetch = async |name: Name, context: ToolContext| {
            tokio::task::yield_now().await;
            let token = value(&context, "auth_token");
            format!("fetched {} with token={token}", name.name)
        };
        let ready = with(InlineSkillScript::with_context("fetch", fetch).unwrap()).await;
        let values = json!({"auth_token": "abc"});
        let output = ready.run_as("my-skill", "fetch", json!({"name": "http://x"}), values);
        assert_eq!(said(output.await), "fetched http://x with token=abc");
    }

    #[tokio::test]
    async fn test_run_skill_script_without_kwargs_ignores_extra_args() {
        let simple = async |name: Name| format!("result: {}", name.name);
        let ready = with(InlineSkillScript::new("simple", simple).unwrap()).await;
        let values = json!({"user_id": "ignored"});
        let output = ready.run_as("my-skill", "simple", json!({"name": "test"}), values);
        assert_eq!(said(output.await), "result: test");
    }

    /// In Python both values would be the same parameter, so the call fails. Here they are in two places. The script reads the value
    /// of the program where it asks for one, and the model cannot change it.
    #[tokio::test]
    async fn test_run_skill_script_conflicting_args_and_kwargs_raises() {
        let process = async |arguments: JsonMap, context: ToolContext| {
            let model = arguments["mode"].as_str().unwrap();
            format!("model={model} program={}", value(&context, "mode"))
        };
        let schema = json!({"type": "object", "additionalProperties": true});
        let script = InlineSkillScript::with_schema("process", schema, process).unwrap();
        let args = json!({"mode": "llm-value"});
        let values = json!({"mode": "runtime-value"});
        let output = with(script)
            .await
            .run_as("my-skill", "process", args, values)
            .await;
        assert_eq!(said(output), "model=llm-value program=runtime-value");
    }

    type Call = (String, Value, ToolContext);

    /// A script of its own type. It writes down each call.
    struct Recorder {
        calls: Arc<Mutex<Vec<Call>>>,
        error: Option<fn() -> ToolError>,
    }

    impl SkillScript for Recorder {
        fn name(&self) -> &'static str {
            "s1"
        }

        fn run<'a>(
            &'a self,
            skill: &'a dyn Skill,
            arguments: Value,
            context: ToolContext,
        ) -> BoxFuture<'a, Result<Vec<Content>, ToolError>> {
            let name = skill.frontmatter().name().to_owned();
            self.calls.lock().unwrap().push((name, arguments, context));
            let output = self
                .error
                .map_or_else(|| Ok(vec![Content::text("recorded")]), |error| Err(error()));
            Box::pin(std::future::ready(output))
        }
    }

    fn recorder(error: Option<fn() -> ToolError>) -> (Recorder, Arc<Mutex<Vec<Call>>>) {
        let calls = Arc::default();
        let recorder = Recorder {
            calls: Arc::clone(&calls),
            error,
        };
        (recorder, calls)
    }

    #[tokio::test]
    async fn test_run_skill_script_forwards_original_context_to_override() {
        let (script, calls) = recorder(None);
        let ready = with(script).await;
        let args = json!({"value": "model", "context": "model-context"});
        let mut context = host(json!({"skill": "host-skill", "args": "host-args"}));
        context.session = Some(Session::new());
        context.call_id = "outer-call".to_owned();
        let arguments = json!({"skill_name": "my-skill", "script_name": "s1", "args": args});
        let output = ready.call(RUN_SKILL_SCRIPT, arguments, context.clone());
        assert_eq!(said(output.await), "recorded");
        let calls = calls.lock().unwrap();
        let [(skill, arguments, seen)] = &calls[..] else {
            panic!("one call");
        };
        assert_eq!(skill, "my-skill");
        assert_eq!(*arguments, args);
        assert_eq!(seen.call_id, "outer-call");
        assert_eq!(seen.values.all_json(), context.values.all_json());
        let sessions = [seen, &context].map(|context| context.session.as_ref().unwrap().id());
        assert_eq!(sessions[0], sessions[1]);
    }

    /// The names of the values of the program are free, also `context`.
    #[tokio::test]
    async fn test_run_skill_script_passes_runtime_kwargs_to_unannotated_overrides() {
        for application in [Value::Null, json!("customer information")] {
            let (script, calls) = recorder(None);
            let values = json!({"user_id": "host", "context": application});
            let args = json!({"value": "model"});
            let output = with(script)
                .await
                .run_as("my-skill", "s1", args.clone(), values.clone())
                .await;
            assert_eq!(said(output), "recorded");
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].1, args);
            assert_eq!(Value::Object(calls[0].2.values.all_json().clone()), values);
        }
    }

    /// A failure goes up one time and as it is. The log has the names, and never the text of the error: it can hold private data.
    #[test]
    fn test_script_failure_propagates_once_through_context_dispatch() {
        let (script, calls) = recorder(Some(|| IoError::other("script failed").into()));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let call = async { with(script).await.run("my-skill", "s1", Value::Null).await };
        let (output, logs) = logs_of(|| runtime.block_on(call));
        let error: Error = failed(output);
        assert_eq!(error.message(), "script failed");
        assert!(error.downcast_ref::<IoError>().is_some());
        assert_eq!(calls.lock().unwrap().len(), 1);
        let logs = logs.join("\n");
        assert!(logs.contains("Error running script 's1' in skill 'my-skill'"));
        assert!(!logs.contains("script failed"));
    }

    #[tokio::test]
    async fn test_code_script_exception_propagates_by_default() {
        let fails = async |_| Err::<String, _>(IoError::other("Something went wrong"));
        let ready = with(InlineSkillScript::without_arguments("boom", fails).unwrap()).await;
        let error = failed(ready.run("my-skill", "boom", Value::Null).await);
        assert_eq!(error.message(), "Something went wrong");
    }

    #[tokio::test]
    async fn test_run_skill_script_error_on_missing_skill() {
        let ready = with(says("s1", "")).await;
        assert_eq!(
            said(ready.run("nonexistent", "s1", Value::Null).await),
            "Error: Skill 'nonexistent' not found."
        );
    }

    #[tokio::test]
    async fn test_run_skill_script_error_on_missing_script() {
        let ready = with(says("s1", "")).await;
        assert_eq!(
            said(ready.run("my-skill", "nonexistent", Value::Null).await),
            "Error: Script 'nonexistent' not found in skill 'my-skill'."
        );
    }

    #[tokio::test]
    async fn test_run_skill_script_error_on_empty_names() {
        let ready = with(says("s1", "")).await;
        assert_eq!(
            said(ready.run("", "s1", Value::Null).await),
            "Error: Skill name cannot be empty."
        );
        assert_eq!(
            said(ready.run("my-skill", "", Value::Null).await),
            "Error: Script name cannot be empty."
        );
    }
}
