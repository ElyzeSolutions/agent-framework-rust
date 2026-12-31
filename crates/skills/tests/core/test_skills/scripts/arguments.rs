//! The shape of the arguments, and the parser that repairs it.

use agent_framework_core::ToolError;
use agent_framework_core::types::ErrorKind;
use agent_framework_skills::{ArgumentParser, InlineSkillScript};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::support::{failed, my_skill, ready_with, run, said, says};

fn world() -> String {
    "world".to_owned()
}

#[derive(Deserialize, JsonSchema)]
struct Name {
    #[serde(default = "world")]
    name: String,
}

fn greet() -> InlineSkillScript {
    let greet = async |name: Name| format!("hello {}", name.name);
    InlineSkillScript::new("greet", greet).unwrap()
}

mod test_array_style_script_args {
    use super::*;

    const REFUSED: &str = "Inline script 'greet' requires keyword arguments (dict), but received a list. Array-style arguments are \
                           only supported for file-based scripts.";

    #[tokio::test]
    async fn test_inline_script_rejects_list_args() {
        for list in [json!(["hello", "--name", "Alice"]), json!([])] {
            let error = failed(run(&greet(), list).await);
            assert_eq!(error.kind(), ErrorKind::InvalidType);
            assert_eq!(error.message(), REFUSED);
        }
    }

    #[tokio::test]
    async fn test_inline_script_error_message_mentions_script_name() {
        let error = failed(run(&says("my-script", ""), json!(["arg1"])).await);
        assert!(error.message().contains("my-script"));
    }

    #[tokio::test]
    async fn test_tool_schema_accepts_array_args() {
        let ready = ready_with(my_skill().with_script(says("s1", "")).unwrap()).await;
        let schema = &ready.tool("run_skill_script").spec().parameters;
        let shapes = schema["properties"]["args"]["oneOf"].as_array().unwrap();
        let types: Vec<_> = shapes.iter().map(|shape| &shape["type"]).collect();
        assert_eq!(types, ["object", "array", "null"]);
    }

    #[tokio::test]
    async fn test_run_skill_script_inline_with_list_args_propagates_error() {
        let ready = ready_with(my_skill().with_script(greet()).unwrap()).await;
        let output = ready.run("my-skill", "greet", json!(["arg1"])).await;
        assert_eq!(failed(output).message(), REFUSED);
    }
}

mod test_skill_script_argument_parser {
    use super::*;

    /// Reads arguments that came as a text with JSON.
    fn json_text() -> ArgumentParser {
        ArgumentParser::new(|arguments| match arguments {
            Value::String(text) => serde_json::from_str(&text).map_err(ToolError::failed),
            Value::Object(_) => Ok(arguments),
            _ => Ok(Value::Null),
        })
    }

    #[tokio::test]
    async fn test_default_no_parser_passes_dict_unchanged() {
        let output = run(&greet(), json!({"name": "Alice"})).await;
        assert_eq!(said(output), "hello Alice");
    }

    #[tokio::test]
    async fn test_script_parser_converts_json_string_to_dict() {
        let script = greet().with_argument_parser(json_text());
        let output = run(&script, json!("{\"name\": \"Alice\"}")).await;
        assert_eq!(said(output), "hello Alice");
    }

    #[tokio::test]
    async fn test_script_parser_passes_dict_through() {
        let script = greet().with_argument_parser(json_text());
        assert_eq!(
            said(run(&script, json!({"name": "Bob"})).await),
            "hello Bob"
        );
    }

    #[tokio::test]
    async fn test_parser_returning_list_still_rejected() {
        let to_list = ArgumentParser::new(|_| Ok(json!(["a", "b"])));
        let script = greet().with_argument_parser(to_list);
        let error = failed(run(&script, json!({"ignored": true})).await);
        assert!(error.message().contains("requires keyword arguments"));
    }

    #[tokio::test]
    async fn test_inline_skill_propagates_parser_to_decorated_scripts() {
        let mut skill = my_skill().with_argument_parser(json_text());
        skill.define_script(greet()).unwrap();
        let script = skill.members().script("greet").unwrap();
        let output = run(&script, json!("{\"name\": \"Carol\"}")).await;
        assert_eq!(said(output), "hello Carol");
    }

    #[tokio::test]
    async fn test_inline_skill_no_parser_leaves_scripts_unparsed() {
        let mut skill = my_skill();
        skill.define_script(greet()).unwrap();
        let script = skill.members().script("greet").unwrap();
        failed(run(&script, json!("{\"name\": \"Carol\"}")).await);
    }

    /// A skill of its own type gives its parser to its scripts itself.
    #[tokio::test]
    async fn test_class_skill_propagates_parser_to_discovered_scripts() {
        use agent_framework_skills::SkillMembers;

        let mut members = SkillMembers::strict();
        let script = greet().with_argument_parser(json_text());
        members.add_script(script).unwrap();
        let script = members.script("greet").unwrap();
        let output = run(&script, json!("{\"name\": \"Dan\"}")).await;
        assert_eq!(said(output), "hello Dan");
    }

    #[tokio::test]
    async fn test_run_skill_script_parses_args_via_provider() {
        let remap = ArgumentParser::new(|arguments| match arguments.get("q") {
            Some(name) => Ok(json!({"name": name})),
            None => Ok(arguments),
        });
        let mut skill = my_skill().with_argument_parser(remap);
        skill.define_script(greet()).unwrap();
        let ready = ready_with(skill).await;
        let output = ready.run("my-skill", "greet", json!({"q": "Eve"})).await;
        assert_eq!(said(output), "hello Eve");
    }

    #[tokio::test]
    async fn test_inline_string_args_without_parser_raises() {
        let error = failed(run(&greet(), json!("{\"name\": \"Alice\"}")).await);
        assert_eq!(error.kind(), ErrorKind::InvalidType);
        assert_eq!(
            error.message(),
            "Inline script 'greet' received string arguments that were not converted to a dict. Configure an 'argument_parser' to \
             convert string-encoded arguments into named keyword arguments."
        );
    }
}
