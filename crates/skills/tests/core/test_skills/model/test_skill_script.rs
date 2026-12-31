use agent_framework_core::types::ErrorKind;
use agent_framework_skills::{InlineSkillScript, SkillScript};
use serde_json::Value;

use super::super::support::{run, said, says};

#[test]
fn test_empty_name_raises() {
    let error = InlineSkillScript::without_arguments("", async |_| ()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(error.message(), "Script name cannot be empty.");
}

#[test]
fn test_whitespace_name_raises() {
    let error = InlineSkillScript::without_arguments("   ", async |_| ()).unwrap_err();
    assert_eq!(error.message(), "Script name cannot be empty.");
}

#[tokio::test]
async fn test_create_with_function() {
    let script = says("analyze", "result").with_description("Run analysis");
    assert_eq!(script.name(), "analyze");
    assert_eq!(script.description(), Some("Run analysis"));
    assert_eq!(said(run(&script, Value::Null).await), "result");
}

mod adding {
    mod test_skill_script_decorator {
        use super::super::super::super::support::my_skill;
        use super::super::*;

        #[tokio::test]
        async fn test_bare_decorator() {
            let mut skill = my_skill();
            skill.define_script(says("analyze", "result")).unwrap();
            let [script] = skill.members().scripts() else {
                panic!("one script");
            };
            assert_eq!(script.name(), "analyze");
            assert_eq!(script.description(), None);
            assert_eq!(said(run(script, Value::Null).await), "result");
        }

        #[tokio::test]
        async fn test_parameterized_decorator() {
            let mut skill = my_skill();
            let script = says("custom-name", "data").with_description("Custom desc");
            skill.define_script(script).unwrap();
            let [script] = skill.members().scripts() else {
                panic!("one script");
            };
            assert_eq!(script.name(), "custom-name");
            assert_eq!(script.description(), Some("Custom desc"));
            assert_eq!(said(run(script, Value::Null).await), "data");
        }

        #[test]
        fn test_multiple_scripts() {
            let mut skill = my_skill();
            skill.define_script(says("script_a", "a")).unwrap();
            skill.define_script(says("script_b", "b")).unwrap();
            let names: Vec<_> = skill
                .members()
                .scripts()
                .iter()
                .map(SkillScript::name)
                .collect();
            assert_eq!(names, ["script_a", "script_b"]);
        }

        #[tokio::test]
        async fn test_async_script() {
            let mut skill = my_skill();
            let script = InlineSkillScript::without_arguments("fetch_data", async |_| {
                tokio::task::yield_now().await;
                "data"
            });
            skill.define_script(script.unwrap()).unwrap();
            let [script] = skill.members().scripts() else {
                panic!("one script");
            };
            assert_eq!(script.name(), "fetch_data");
            assert_eq!(said(run(script, Value::Null).await), "data");
        }
    }

    mod test_skill_with_scripts {
        use super::super::super::super::support::my_skill;
        use super::super::*;

        #[test]
        fn test_default_empty_scripts() {
            assert!(my_skill().members().scripts().is_empty());
        }

        #[test]
        fn test_scripts_at_construction() {
            let skill = my_skill().with_script(says("s1", "")).unwrap();
            let [script] = skill.members().scripts() else {
                panic!("one script");
            };
            assert_eq!(script.name(), "s1");
        }
    }
}
