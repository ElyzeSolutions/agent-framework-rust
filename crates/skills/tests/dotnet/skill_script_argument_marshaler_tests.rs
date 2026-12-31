//! `SkillScriptArgumentMarshalerTests`: what the model wrote becomes the arguments of a script in code.

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ToolContext, ToolError};
use agent_framework_skills::{ArgumentParser, InlineSkillScript, Skill, SkillScript};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::support::{Output, script, skill, text};

#[derive(Deserialize, JsonSchema)]
struct Search {
    query: String,
}

fn search() -> InlineSkillScript {
    let search = async |search: Search| format!("found: {}", search.query);
    InlineSkillScript::new("search", search).unwrap()
}

async fn run(script: &dyn SkillScript, arguments: Value) -> Output {
    let skill = skill("s");
    let output = script.run(&skill, arguments, ToolContext::default());
    output.await
}

#[tokio::test]
async fn default_marshaler_json_null_returns_empty_async() {
    assert_eq!(text(run(&script("test"), Value::Null).await), "ok");
}

#[tokio::test]
async fn default_marshaler_number_arguments_throws_async() {
    for (arguments, kind) in [
        (json!(42), "number"),
        (json!(0), "number"),
        (json!(false), "boolean"),
    ] {
        for script in [search(), script("test")] {
            let Err(ToolError::Failed(error)) = run(&script, arguments.clone()).await else {
                panic!("the script ran");
            };
            assert_eq!(error.kind(), ErrorKind::InvalidType);
            let expected = format!("but received a {kind}.");
            assert!(error.message().ends_with(&expected), "{error}");
        }
    }
}

#[tokio::test]
async fn inline_skill_script_script_level_marshaler_overrides_skill_level_async() {
    let fails = ArgumentParser::new(|_| Err(ToolError::message("the parser of the skill ran")));
    let reads_text = ArgumentParser::new(|arguments| {
        let text = arguments.as_str().unwrap_or_default();
        Ok(serde_json::from_str(text)?)
    });
    let mut skill = skill("test-skill").with_argument_parser(fails);
    let own = search().with_argument_parser(reads_text);
    skill.define_script(own).unwrap();
    let script = skill.script("search").await.unwrap().unwrap();
    let output = run(&script, json!(r#"{"query": "test"}"#)).await;
    assert_eq!(text(output), "found: test");
}
