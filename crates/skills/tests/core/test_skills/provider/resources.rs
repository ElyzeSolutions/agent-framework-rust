//! The tool that reads a resource.

use std::io::Error as IoError;

use agent_framework_core::ToolContext;
use agent_framework_skills::{InlineSkill, InlineSkillResource};
use serde_json::{Value, json};

use super::super::support::{Ready, document, failed, my_skill, ready_with, said, says};

/// The skill with one resource.
async fn with(resource: InlineSkillResource) -> Ready {
    ready_with(my_skill().with_resource(resource).unwrap()).await
}

mod test_skills_provider_code_skill {
    use super::*;

    #[tokio::test]
    async fn test_read_static_resource() {
        let ready = with(document("ref", "static content")).await;
        assert_eq!(said(ready.read("my-skill", "ref").await), "static content");
    }

    #[tokio::test]
    async fn test_read_callable_resource_sync() {
        let schema = |_| std::future::ready("CREATE TABLE users");
        let ready = with(InlineSkillResource::new("get_schema", schema).unwrap()).await;
        let text = said(ready.read("my-skill", "get_schema").await);
        assert_eq!(text, "CREATE TABLE users");
    }

    #[tokio::test]
    async fn test_read_callable_resource_async() {
        let data = async |_| {
            tokio::task::yield_now().await;
            "async data"
        };
        let ready = with(InlineSkillResource::new("get_data", data).unwrap()).await;
        assert_eq!(said(ready.read("my-skill", "get_data").await), "async data");
    }

    #[tokio::test]
    async fn test_read_resource_case_insensitive() {
        let ready = with(document("MyRef", "content")).await;
        assert_eq!(said(ready.read("my-skill", "myref").await), "content");
        assert_eq!(said(ready.read("MY-SKILL", "MYREF").await), "content");
    }

    #[tokio::test]
    async fn test_read_unknown_resource_returns_error() {
        let ready = ready_with(my_skill()).await;
        assert_eq!(
            said(ready.read("my-skill", "nonexistent").await),
            "Error: Resource 'nonexistent' not found in skill 'my-skill'."
        );
    }

    /// The text value with this name, from the values of the program.
    fn value(context: &ToolContext, name: &str) -> String {
        let value = context.values.json(name).and_then(Value::as_str);
        value.unwrap_or("none").to_owned()
    }

    #[tokio::test]
    async fn test_read_callable_resource_sync_with_kwargs() {
        let config = |context: ToolContext| {
            std::future::ready(format!("config for {}", value(&context, "user_id")))
        };
        let ready = with(InlineSkillResource::new("get_user_config", config).unwrap()).await;
        let values = json!({"user_id": "user_123"});
        let output = ready.read_as("my-skill", "get_user_config", values).await;
        assert_eq!(said(output), "config for user_123");
    }

    #[tokio::test]
    async fn test_read_callable_resource_async_with_kwargs() {
        let data = async |context: ToolContext| {
            tokio::task::yield_now().await;
            format!("data with token={}", value(&context, "auth_token"))
        };
        let ready = with(InlineSkillResource::new("get_user_data", data).unwrap()).await;
        let values = json!({"auth_token": "abc"});
        let output = ready.read_as("my-skill", "get_user_data", values).await;
        assert_eq!(said(output), "data with token=abc");
    }

    #[tokio::test]
    async fn test_read_callable_resource_without_kwargs_ignores_extra_args() {
        let resource = InlineSkillResource::new("static_resource", async |_| "static content");
        let ready = with(resource.unwrap()).await;
        let values = json!({"user_id": "ignored"});
        let output = ready.read_as("my-skill", "static_resource", values).await;
        assert_eq!(said(output), "static content");
    }

    /// Reads a resource that gives this value, and reads the text as JSON.
    async fn json_of(value: Value) -> Value {
        let resource = InlineSkillResource::new("data", move |_| std::future::ready(value.clone()));
        let ready = with(resource.unwrap()).await;
        serde_json::from_str(&said(ready.read("my-skill", "data").await)).unwrap()
    }

    #[tokio::test]
    async fn test_read_callable_resource_returns_dict() {
        let config = json!({"max_retries": 3, "timeout": 30});
        assert_eq!(json_of(config.clone()).await, config);
    }

    #[tokio::test]
    async fn test_read_callable_resource_returns_list() {
        let items = json!([1, 2, 3]);
        let resource = InlineSkillResource::new("get_items", async |_| json!([1, 2, 3])).unwrap();
        let ready = with(resource).await;
        let output = ready.read("my-skill", "get_items").await.unwrap();
        let texts = output.iter().map(|content| content.as_text().unwrap());
        // A list gives the model all its items. How they are split into parts is the rule of all tools.
        let text = texts.collect::<Vec<_>>().join(",");
        let read: Value = serde_json::from_str(&text)
            .or_else(|_| serde_json::from_str(&format!("[{text}]")))
            .unwrap();
        assert_eq!(read, items);
    }

    #[tokio::test]
    async fn test_read_callable_resource_returns_none() {
        let ready = with(InlineSkillResource::new("get_nothing", async |_| ()).unwrap()).await;
        assert_eq!(said(ready.read("my-skill", "get_nothing").await), "");
    }
}

mod test_skills_provider_edge_cases {
    use super::*;

    #[tokio::test]
    async fn test_read_callable_resource_exception_propagates() {
        let explode = |_| std::future::ready(Err::<String, _>(IoError::other("boom")));
        let ready = with(InlineSkillResource::new("exploding", explode).unwrap()).await;
        let error = failed(ready.read("my-skill", "exploding").await);
        assert_eq!(error.message(), "boom");
        assert!(error.downcast_ref::<IoError>().is_some());
    }

    #[tokio::test]
    async fn test_read_async_callable_resource_exception_propagates() {
        let explode = async |_| {
            tokio::task::yield_now().await;
            Err::<String, _>(IoError::other("async boom"))
        };
        let ready = with(InlineSkillResource::new("async_exploding", explode).unwrap()).await;
        let error = failed(ready.read("my-skill", "async_exploding").await);
        assert_eq!(error.message(), "async boom");
    }

    #[tokio::test]
    async fn test_read_skill_resource_whitespace_skill_name_returns_error() {
        let ready = ready_with(my_skill()).await;
        assert_eq!(
            said(ready.read("   ", "ref").await),
            "Error: Skill name cannot be empty."
        );
    }

    #[tokio::test]
    async fn test_read_skill_resource_whitespace_resource_name_returns_error() {
        let ready = ready_with(my_skill()).await;
        assert_eq!(
            said(ready.read("my-skill", "   ").await),
            "Error: Resource name cannot be empty."
        );
    }
}

mod test_skills_provider_factories {
    use super::*;

    #[tokio::test]
    async fn test_read_skill_resource_tool_returns_content() {
        let ready = with(document("ref", "reference data")).await;
        assert_eq!(said(ready.read("my-skill", "ref").await), "reference data");
    }
}

/// A script is never read as a resource.
mod test_read_skill_resource_with_scripts {
    use agent_framework_skills::InlineSkillScript;

    use super::*;

    async fn read(skill: InlineSkill, name: &str) -> String {
        said(ready_with(skill).await.read("my-skill", name).await)
    }

    #[tokio::test]
    async fn test_reads_script_with_static_content() {
        let skill = my_skill().with_script(says("generate.py", "print('hello')"));
        let text = read(skill.unwrap(), "generate.py").await;
        assert!(text.contains("not found"));
    }

    #[tokio::test]
    async fn test_script_not_accessible_via_read_resource() {
        let skill = my_skill().with_script(says("run.py", "script output"));
        assert!(read(skill.unwrap(), "run.py").await.contains("not found"));
    }

    #[tokio::test]
    async fn test_async_script_not_accessible_via_read_resource() {
        let script = InlineSkillScript::without_arguments("run.py", async |_| {
            tokio::task::yield_now().await;
            "async output"
        });
        let skill = my_skill().with_script(script.unwrap()).unwrap();
        assert!(read(skill, "run.py").await.contains("not found"));
    }

    #[tokio::test]
    async fn test_script_case_insensitive_not_in_resources() {
        let skill = my_skill().with_script(says("Generate.py", "code"));
        let text = read(skill.unwrap(), "generate.py").await;
        assert!(text.contains("not found"));
    }

    #[tokio::test]
    async fn test_resource_takes_priority_over_script() {
        let skill = my_skill()
            .with_resource(document("data.py", "resource content"))
            .and_then(|skill| skill.with_script(says("data.py", "script content")));
        assert_eq!(read(skill.unwrap(), "data.py").await, "resource content");
    }

    #[tokio::test]
    async fn test_script_function_error_not_exposed_via_resources() {
        let fails = async |_| Err::<String, _>(IoError::other("boom"));
        let script = InlineSkillScript::without_arguments("bad.py", fails).unwrap();
        let text = read(my_skill().with_script(script).unwrap(), "bad.py").await;
        assert!(text.contains("not found"));
        assert!(!text.contains("boom"));
    }
}
