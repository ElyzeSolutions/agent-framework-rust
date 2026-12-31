//! A script that asks for the context of its call.

mod test_inline_skill_script_context {
    use std::io::Error as IoError;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use agent_framework_core::types::{ErrorKind, JsonMap};
    use agent_framework_core::{Json, ToolContext};
    use agent_framework_skills::{ArgumentParser, InlineSkillScript, SkillScript};
    use schemars::JsonSchema;
    use serde::Deserialize;
    use serde_json::{Value, json};
    use tokio::sync::Barrier;

    use super::super::super::support::{
        content, failed, host, my_skill, ready_with, run, said, skill,
    };

    fn usual() -> String {
        "default".to_owned()
    }

    #[derive(Deserialize, JsonSchema)]
    struct Input {
        #[serde(default = "usual")]
        value: String,
    }

    #[derive(Deserialize, JsonSchema)]
    struct Required {
        value: String,
    }

    /// What a script saw: its argument, the other arguments of the model, and all values of the program.
    fn seen(value: &str, others: &JsonMap, context: &ToolContext) -> Json<Value> {
        Json(json!({"value": value, "others": others, "values": context.values.all_json()}))
    }

    #[tokio::test]
    async fn test_injects_context_without_merging_host_values() {
        #[derive(Deserialize, JsonSchema)]
        struct Open {
            value: String,
            #[serde(flatten)]
            others: std::collections::HashMap<String, Value>,
        }
        let closed = async |input: Required, context: ToolContext| {
            seen(&input.value, &JsonMap::new(), &context)
        };
        let open = async |input: Open, context: ToolContext| {
            seen(&input.value, &input.others.into_iter().collect(), &context)
        };
        let cases = [
            (
                InlineSkillScript::with_context("analyze", closed).unwrap(),
                json!({}),
            ),
            (
                InlineSkillScript::with_context("analyze", open).unwrap(),
                json!({"tenant_id": "model-tenant", "context": "model-context"}),
            ),
        ];
        let values = json!({
            "tenant_id": "host-tenant",
            "value": "host",
            "ctx": "host-ctx",
            "skill": "host-skill",
            "args": "host-args",
            "context": "host-context",
        });
        for (script, others) in cases {
            let mut arguments = others.clone();
            arguments["value"] = json!("model");
            let ready = ready_with(my_skill().with_script(script).unwrap()).await;
            let output = ready
                .run_as("my-skill", "analyze", arguments, values.clone())
                .await;
            let read: Value = serde_json::from_str(&said(output)).unwrap();
            let expected = json!({"value": "model", "others": others, "values": values});
            assert_eq!(read, expected);
        }
    }

    #[tokio::test]
    async fn test_context_only_callback_has_no_model_parameters() {
        let person = async |context: ToolContext| context.values.json("user").cloned().unwrap();
        let script = InlineSkillScript::without_arguments("analyze", person).unwrap();
        assert_eq!(script.parameters_schema(), None);
        let context = host(json!({"user": "u42"}));
        let owner = skill("s", "d", "c");
        let output = script.run(&owner, Value::Null, context);
        assert_eq!(said(output.await), "u42");
    }

    /// The context has no name among the arguments. So a model that sends one gets an error about an unknown name.
    #[tokio::test]
    async fn test_script_arguments_cannot_supply_context() {
        let script = || {
            let never = async |_: ToolContext| -> String { panic!("the script must not run") };
            InlineSkillScript::without_arguments("analyze", never).unwrap()
        };
        let context = json!({"ctx": "model"});
        let parsed = {
            let context = context.clone();
            ArgumentParser::new(move |_| Ok(context.clone()))
        };
        for (script, arguments) in [
            (script(), context),
            (
                script().with_argument_parser(parsed),
                json!({"raw": "value"}),
            ),
        ] {
            let error = failed(run(&script, arguments).await);
            assert_eq!(error.kind(), ErrorKind::InvalidArguments);
            assert!(error.message().contains("ctx"));
        }
    }

    #[tokio::test]
    async fn test_argument_parser_runs_once_before_injection() {
        let cases = [
            (json!("{\"value\": \"parsed\"}"), "parsed"),
            (json!(["parsed"]), "parsed"),
            (json!({"value": "parsed"}), "parsed"),
            (Value::Null, "default"),
        ];
        for (raw, expected) in cases {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let parser = {
                let calls = Arc::clone(&calls);
                ArgumentParser::new(move |arguments| {
                    let is_none = arguments.is_null();
                    calls.lock().unwrap().push(arguments);
                    Ok(if is_none {
                        Value::Null
                    } else {
                        json!({"value": "parsed"})
                    })
                })
            };
            let echo = async |input: Input, _: ToolContext| input.value;
            let script = InlineSkillScript::with_context("analyze", echo).unwrap();
            let script = script.with_argument_parser(parser);
            assert_eq!(said(run(&script, raw.clone()).await), expected);
            assert_eq!(*calls.lock().unwrap(), [raw]);
        }
    }

    #[tokio::test]
    async fn test_context_injection_leaves_reused_arguments_unchanged() {
        let echo = async |input: Required, context: ToolContext| {
            let tenant = context.values.json("tenant_id").unwrap().as_str().unwrap();
            format!("{} {tenant}", input.value)
        };
        let arguments = json!({"value": "model"});
        let same = {
            let arguments = arguments.clone();
            ArgumentParser::new(move |_| Ok(arguments.clone()))
        };
        let script = InlineSkillScript::with_context("analyze", echo).unwrap();
        for script in [script.clone(), script.with_argument_parser(same)] {
            for tenant in ["first", "second"] {
                let context = host(json!({"tenant_id": tenant}));
                let owner = skill("s", "d", "c");
                let output = script.run(&owner, arguments.clone(), context).await;
                assert_eq!(said(output), format!("model {tenant}"));
            }
        }
    }

    #[tokio::test]
    async fn test_invalid_argument_shapes_are_rejected() {
        for (wrong, message) in [
            (json!("unparsed"), "argument_parser"),
            (json!(["array"]), "requires keyword arguments"),
        ] {
            let never = async |_: ToolContext| -> String { panic!("the script must not run") };
            let script = InlineSkillScript::without_arguments("analyze", never).unwrap();
            let error = failed(run(&script, wrong.clone()).await);
            assert_eq!(error.kind(), ErrorKind::InvalidType);
            assert!(error.message().contains(message));

            let parser = ArgumentParser::new(move |_| Ok(wrong.clone()));
            let script = script.with_argument_parser(parser);
            let error = failed(run(&script, Value::Null).await);
            assert!(error.message().contains(message));
        }
    }

    #[tokio::test]
    async fn test_callback_failure_propagates_without_retry() {
        for waits in [false, true] {
            let calls = Arc::new(AtomicUsize::new(0));
            let fails = {
                let calls = Arc::clone(&calls);
                move |_: ToolContext| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    async move {
                        if waits {
                            tokio::task::yield_now().await;
                        }
                        Err::<String, _>(IoError::other("script failed"))
                    }
                }
            };
            let script = InlineSkillScript::without_arguments("analyze", fails).unwrap();
            let error = failed(run(&script, Value::Null).await);
            assert_eq!(error.message(), "script failed");
            assert!(error.downcast_ref::<IoError>().is_some());
            assert_eq!(calls.load(Ordering::Relaxed), 1);
        }
    }

    #[tokio::test]
    async fn test_concurrent_invocations_keep_context_separate() {
        let both = Arc::new(Barrier::new(2));
        let wait = move |context: ToolContext| {
            let both = Arc::clone(&both);
            async move {
                both.wait().await;
                context.values.json("tenant_id").cloned().unwrap()
            }
        };
        let script = InlineSkillScript::without_arguments("analyze", wait).unwrap();
        let owner = skill("s", "d", "c");
        let [first, second] = ["first", "second"]
            .map(|tenant| script.run(&owner, Value::Null, host(json!({"tenant_id": tenant}))));
        let runs = async { tokio::join!(first, second) };
        let (first, second) = tokio::time::timeout(Duration::from_secs(5), runs)
            .await
            .unwrap();
        assert_eq!([said(first), said(second)], ["first", "second"]);
    }

    #[tokio::test]
    async fn test_decorated_scripts_inject_context_through_provider() {
        let echo = async |input: Required, context: ToolContext| {
            let host = context.values.json("value").unwrap().as_str().unwrap();
            format!("{} {host}", input.value)
        };
        let parser = ArgumentParser::new(|arguments| Ok(json!({"value": arguments["input"]})));
        let mut skill = my_skill().with_argument_parser(parser);
        let script = InlineSkillScript::with_context("analyze", echo).unwrap();
        skill.define_script(script).unwrap();
        let schema = skill.members().scripts()[0].parameters_schema().unwrap();
        let names: Vec<_> = schema["properties"].as_object().unwrap().keys().collect();
        assert_eq!(names, ["value"]);
        let text = content(&skill).await;
        assert!(text.contains("\"value\""));
        assert!(!text.contains("context"));
        let ready = ready_with(skill).await;
        let output = ready
            .run_as(
                "my-skill",
                "analyze",
                json!({"input": "model"}),
                json!({"value": "host"}),
            )
            .await;
        assert_eq!(said(output), "model host");
    }
}
