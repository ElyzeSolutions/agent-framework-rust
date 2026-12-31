use agent_framework_core::ToolContext;
use agent_framework_core::types::ErrorKind;
use agent_framework_skills::{InlineSkillResource, SkillResource};

use super::super::support::{document, said};

#[tokio::test]
async fn test_static_content() {
    let resource = document("ref", "static content");
    assert_eq!(resource.name(), "ref");
    for _ in 0..2 {
        let output = resource.read(ToolContext::default()).await;
        assert_eq!(said(output), "static content");
    }
}

#[tokio::test]
async fn test_callable_function() {
    let resource = InlineSkillResource::new("func", async |_| "dynamic").unwrap();
    assert_eq!(resource.name(), "func");
    assert_eq!(said(resource.read(ToolContext::default()).await), "dynamic");
}

#[test]
fn test_with_description() {
    let resource = document("ref", "data").with_description("A reference doc.");
    assert_eq!(resource.description(), Some("A reference doc."));
}

mod edge_cases {
    mod test_skill_resource_edge_cases {
        use super::super::*;

        #[test]
        fn test_empty_name_raises() {
            let error = InlineSkillResource::text("", "data").unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert_eq!(error.message(), "Resource name cannot be empty.");
        }

        #[test]
        fn test_whitespace_only_name_raises() {
            let error = InlineSkillResource::text("   ", "data").unwrap_err();
            assert_eq!(error.message(), "Resource name cannot be empty.");
        }

        #[test]
        fn test_description_defaults_to_none() {
            assert_eq!(document("ref", "data").description(), None);
        }
    }

    mod test_skill_resource_decorator_edge_cases {
        use super::super::super::super::support::skill;
        use super::super::*;

        /// Rust has no text of a function at run time, so a description comes only from the caller, as in Python.
        #[test]
        fn test_decorator_no_docstring_description_is_none() {
            let mut skill = skill("my-skill", "A skill.", "Body");
            let resource = InlineSkillResource::new("no_docs", async |_| "data").unwrap();
            skill.add_resource(resource).unwrap();
            assert_eq!(skill.members().resources()[0].description(), None);
        }

        #[test]
        fn test_decorator_with_name_only() {
            let mut skill = skill("my-skill", "A skill.", "Body");
            let resource = InlineSkillResource::new("custom-name", async |_| "data").unwrap();
            skill.add_resource(resource).unwrap();
            let resource = &skill.members().resources()[0];
            assert_eq!(resource.name(), "custom-name");
            assert_eq!(resource.description(), None);
        }

        #[test]
        fn test_decorator_with_description_only() {
            let mut skill = skill("my-skill", "A skill.", "Body");
            let resource = InlineSkillResource::new("get_data", async |_| "data").unwrap();
            skill
                .add_resource(resource.with_description("Custom desc"))
                .unwrap();
            let resource = &skill.members().resources()[0];
            assert_eq!(resource.name(), "get_data");
            assert_eq!(resource.description(), Some("Custom desc"));
        }
    }
}

mod read {
    mod test_skill_resource_read {
        use std::io::Error as IoError;

        use agent_framework_core::types::Error;
        use serde_json::json;

        use super::super::super::super::support::{Output, failed, host};
        use super::super::*;

        async fn read(resource: InlineSkillResource) -> Output {
            resource.read(host(json!({"user_id": "u42"}))).await
        }

        /// Gives the person of the run.
        fn user(context: &ToolContext) -> String {
            let user = context.values.json("user_id").unwrap();
            format!("user={}", user.as_str().unwrap())
        }

        #[tokio::test]
        async fn test_read_static_content() {
            assert_eq!(said(read(document("ref", "hello")).await), "hello");
        }

        #[tokio::test]
        async fn test_read_sync_function() {
            let computed = |_| std::future::ready("computed");
            let resource = InlineSkillResource::new("ref", computed).unwrap();
            assert_eq!(said(read(resource).await), "computed");
        }

        #[tokio::test]
        async fn test_read_async_function() {
            let resource = InlineSkillResource::new("ref", async |_| {
                tokio::task::yield_now().await;
                "async result"
            });
            assert_eq!(said(read(resource.unwrap()).await), "async result");
        }

        #[tokio::test]
        async fn test_read_function_with_kwargs() {
            let config = |context: ToolContext| std::future::ready(user(&context));
            let resource = InlineSkillResource::new("ref", config).unwrap();
            assert_eq!(said(read(resource).await), "user=u42");
        }

        #[tokio::test]
        async fn test_read_async_function_with_kwargs() {
            let resource = InlineSkillResource::new("ref", async |context: ToolContext| {
                tokio::task::yield_now().await;
                user(&context)
            });
            assert_eq!(said(read(resource.unwrap()).await), "user=u42");
        }

        #[tokio::test]
        async fn test_read_function_without_kwargs_ignores_extra() {
            let resource = InlineSkillResource::new("ref", async |_| "fixed").unwrap();
            assert_eq!(said(read(resource).await), "fixed");
        }

        #[tokio::test]
        async fn test_read_function_raises_propagates() {
            let fails = async |_| Err::<String, _>(IoError::other("boom"));
            let error: Error = failed(read(InlineSkillResource::new("ref", fails).unwrap()).await);
            assert_eq!(error.message(), "boom");
            assert!(error.downcast_ref::<IoError>().is_some());
        }
    }
}
