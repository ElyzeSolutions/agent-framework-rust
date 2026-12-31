//! Rules of skills in code.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ArgumentError, ToolContext, ToolError};
use agent_framework_skills::{
    ArgumentParser, InlineSkill, InlineSkillResource, InlineSkillScript, Skill, SkillFrontmatter,
    SkillResource, SkillScript, SkillsProvider,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{call, skill, text, turn};

fn document(name: &str) -> InlineSkillResource {
    InlineSkillResource::text(name, "text").unwrap()
}

fn nothing(name: &str) -> InlineSkillScript {
    InlineSkillScript::without_arguments(name, async |_| ()).unwrap()
}

#[tokio::test]
async fn the_text_of_a_skill_is_the_one_of_python() {
    let schema = json!({
        "type": "object",
        "title": "convert_input",
        "properties": {
            "value": {"type": "number", "title": "Value"},
            "to": {"type": "string", "title": "To", "default": "kmé <&>"},
        },
        "required": ["value"],
    });
    let convert = InlineSkillScript::with_schema("convert", schema, async |_: Value, _| ());
    let skill = skill(
        "unit-converter",
        "Converts \"miles\" & <km>",
        "Use <table> & 'x'.",
    )
    .with_resource(document("table").with_description("Conversion 'table'"))
    .and_then(|skill| skill.with_resource(document("plain").with_description("")))
    .and_then(|skill| skill.with_script(convert.unwrap().with_description("Convert <a> value")))
    .and_then(|skill| skill.with_script(nothing("no_args")));
    let expected = r#"<name>unit-converter</name>
<description>Converts &quot;miles&quot; &amp; &lt;km&gt;</description>

<instructions>
Use <table> & 'x'.
</instructions>

<available_resources>
  <resource name="table" description="Conversion &#x27;table&#x27;"/>
  <resource name="plain"/>
</available_resources>

<available_scripts>
  <script name="convert" description="Convert &lt;a&gt; value">
    <parameters_schema>{"properties": {"to": {"default": "km\u00e9 &lt;&amp;&gt;", "title": "To", "type": "string"}, "value": {"title": "Value", "type": "number"}}, "required": ["value"], "title": "convert_input", "type": "object"}</parameters_schema>
  </script>
  <script name="no_args"/>
</available_scripts>"#;
    assert_eq!(&*skill.unwrap().content().await.unwrap(), expected);
}

#[tokio::test]
async fn a_late_member_is_found_but_not_in_the_text() {
    let mut skill = skill("late", "Late.", "Body");
    let before = skill.content().await.unwrap();
    skill.add_resource(document("new-doc")).unwrap();
    skill.add_script(nothing("new-script")).unwrap();
    assert_eq!(skill.content().await.unwrap(), before);
    assert!(skill.resource("NEW-DOC").await.unwrap().is_some());
    assert!(skill.script("new-script").await.unwrap().is_some());
}

#[test]
fn two_members_with_one_name_are_refused() {
    let mut skill = skill("twice", "Twice.", "Body");
    skill.add_resource(document("Guide")).unwrap();
    let error = skill.add_resource(document("guide")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(
        error.message(),
        "The skill has resource names that differ only by case: 'Guide' and 'guide'."
    );
    // `ß` and `ss` are two names, because only the case does not count.
    skill.add_resource(document("straße")).unwrap();
    skill.add_resource(document("strasse")).unwrap();
    // A script is no resource, so it can have the same name.
    skill.add_script(nothing("Guide")).unwrap();
    assert!(skill.add_script(nothing("Guide")).is_err());
}

#[test]
fn a_name_with_a_line_break_is_refused() {
    for name in ["abc\n", "a b", "ä", "a_b", "-", "a-"] {
        let error = SkillFrontmatter::new(name, "Text.").unwrap_err();
        assert!(
            error.message().starts_with("Invalid skill name"),
            "{name:?}"
        );
    }
    // Letters count, not bytes.
    SkillFrontmatter::new("a", "é".repeat(1024)).unwrap();
    SkillFrontmatter::new("a", "é".repeat(1025)).unwrap_err();
}

#[derive(Deserialize, JsonSchema)]
struct Miles {
    value: f64,
}

/// A script that counts its runs.
fn counted(runs: &Arc<AtomicUsize>) -> InlineSkillScript {
    let runs = Arc::clone(runs);
    let run = move |miles: Miles| {
        runs.fetch_add(1, Ordering::Relaxed);
        std::future::ready(json!(miles.value))
    };
    InlineSkillScript::new("convert", run).unwrap()
}

#[tokio::test]
async fn wrong_arguments_stop_the_script_and_name_the_place() {
    let runs = Arc::default();
    let owner = skill("units", "Units.", "Body");
    let script = counted(&runs);
    for (arguments, path) in [
        (json!({}), "value"),
        (json!({"value": 1, "valeu": 2}), "*"),
        (json!({"value": "5"}), "value"),
        (Value::Null, "value"),
    ] {
        let output = script.run(&owner, arguments.clone(), ToolContext::default());
        let Err(ToolError::Failed(error)) = output.await else {
            panic!("the script accepts {arguments}");
        };
        assert_eq!(error.kind(), ErrorKind::InvalidArguments);
        let place = error.detail::<ArgumentError>().unwrap();
        assert_eq!(place.path, path, "{arguments}");
    }
    assert_eq!(runs.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn the_parser_of_a_script_wins_over_the_one_of_the_skill() {
    let gives = |value: f64| ArgumentParser::new(move |_| Ok(json!({"value": value})));
    let mut skill = skill("units", "Units.", "Body").with_argument_parser(gives(1.0));
    let runs = Arc::default();
    let own = counted(&runs).with_argument_parser(gives(2.0));
    skill.define_script(own).unwrap();
    let script = skill.script("convert").await.unwrap().unwrap();
    let output = script.run(&skill, Value::Null, ToolContext::default());
    assert_eq!(text(&output.await.unwrap()), "2.0");
}

#[tokio::test]
async fn a_script_that_is_added_as_it_is_gets_no_parser() {
    let parser = ArgumentParser::new(|_| Ok(json!({"value": 1.0})));
    let runs = Arc::default();
    let skill = skill("units", "Units.", "Body")
        .with_argument_parser(parser)
        .with_script(counted(&runs))
        .unwrap();
    let script = skill.script("convert").await.unwrap().unwrap();
    let output = script.run(&skill, json!("text"), ToolContext::default());
    assert!(output.await.is_err());
}

#[tokio::test]
async fn a_function_resource_runs_for_each_read() {
    let reads = AtomicUsize::new(0);
    let count = move |_| {
        let read = reads.fetch_add(1, Ordering::Relaxed);
        std::future::ready(json!(read))
    };
    let resource = InlineSkillResource::new("count", count).unwrap();
    for expected in ["0", "1"] {
        let output = resource.read(ToolContext::default()).await.unwrap();
        assert_eq!(text(&output), expected);
    }
}

/// Says when it is dropped.
struct Dropped(Arc<AtomicUsize>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[tokio::test]
async fn a_dropped_run_stops_a_script_that_waits() {
    let dropped = Arc::new(AtomicUsize::new(0));
    let wait = {
        let dropped = Arc::clone(&dropped);
        move |_| {
            let guard = Dropped(Arc::clone(&dropped));
            async move {
                std::future::pending::<()>().await;
                drop(guard);
            }
        }
    };
    let script = InlineSkillScript::without_arguments("wait", wait).unwrap();
    let skill: InlineSkill = skill("slow", "Slow.", "Body").with_script(script).unwrap();
    let turn = turn(&SkillsProvider::new([skill])).await;
    let context = ToolContext::default();
    let arguments = json!({"skill_name": "slow", "script_name": "wait"});
    let run = call(&turn, "run_skill_script", arguments, context.clone());
    let run = tokio::time::timeout(Duration::from_millis(20), run);
    assert!(run.await.is_err());
    assert_eq!(dropped.load(Ordering::Relaxed), 1);
    assert!(context.result_properties.take().is_empty());
}
