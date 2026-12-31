//! Definitions from outside: too large, too deep, or with names that the program did not allow. And secrets in texts and logs.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;

use agent_framework_core::{AgentExt as _, Environment};
use agent_framework_declarative::{AgentFactory, AllowedValues, WorkflowFactory, from_yaml};
use agent_framework_testkit::{FakeClient, Logs, in_time};
use serde_json::{Value, json};
use tempfile::tempdir;

use crate::support::flow::{Flow, refused};

const SECRET: &str = "sk-very-secret";

#[test]
fn a_definition_of_workflows_has_limits() {
    let say =
        |id: usize| json!({"kind": "SendActivity", "id": format!("say_{id}"), "activity": "x"});
    let mut deep = say(0);
    for level in 0..40 {
        deep = json!({"kind": "If", "id": format!("if_{level}"), "condition": "=true", "then": [deep]});
    }
    let many: Value = (0..10_001).map(say).collect();
    for (actions, limit) in [(json!([deep]), "32"), (many, "10000")] {
        let error = refused(&json!({"actions": actions})).to_string();
        assert!(error.contains(limit) && error.len() < 1_000, "{error}");
    }
}

#[test]
fn a_yaml_text_has_limits() {
    let deep = format!("{}1{}", "[".repeat(100), "]".repeat(100));
    let wide = format!("[{}1]", "1,".repeat(100_001));
    // Each alias counts again, so a small text cannot become a large value.
    let mut bomb = "a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n".to_owned();
    for level in 1..10 {
        let before = format!("*a{}", level - 1);
        let line = vec![before; 10].join(", ");
        writeln!(bomb, "a{level}: &a{level} [{line}]").unwrap();
    }
    let long = " ".repeat(5 * 1024 * 1024);
    let start = Instant::now();
    for text in [deep, wide, bomb, long] {
        assert!(from_yaml(&text).unwrap_err().to_string().len() < 1_000);
    }
    assert!(start.elapsed().as_secs() < 20);
}

#[test]
fn a_mark_at_the_start_of_a_file_is_no_part_of_the_first_name() {
    let value = from_yaml("\u{feff}kind: Prompt\nname: test\n").unwrap();
    assert_eq!(value.get("kind").unwrap().to_text(), "Prompt");
}

/// A workflow file in an allowed folder, with an agent in this file.
async fn agent_in(file: &str) -> Result<(), String> {
    let place = tempdir().unwrap();
    let folder = place.path().join("agents");
    std::fs::create_dir(&folder).unwrap();
    let agent = "kind: Prompt\nname: Helper\n";
    std::fs::write(place.path().join("outside.yaml"), agent).unwrap();
    std::fs::write(folder.join("inside.yaml"), agent).unwrap();
    agent_framework_testkit::symlink(place.path().join("outside.yaml"), folder.join("link.yaml"))
        .unwrap();
    let file = file.replace("PLACE", place.path().to_str().unwrap());
    let workflow = folder.join("workflow.yaml");
    let yaml = json!({
        "agents": {"Helper": {"file": file}},
        "actions": [{"kind": "InvokeAzureAgent", "agent": "Helper"}],
    });
    std::fs::write(&workflow, yaml.to_string()).unwrap();
    let factory = WorkflowFactory::new()
        .agent_factory(AgentFactory::new().client(FakeClient::default()))
        .agent_folder(&folder);
    let made = in_time(factory.workflow_from_file(&workflow)).await;
    made.map(drop).map_err(|error| error.to_string())
}

#[tokio::test]
async fn an_agent_file_never_leaves_its_folder() {
    assert_eq!(agent_in("inside.yaml").await, Ok(()));
    assert_eq!(agent_in("./inside.yaml").await, Ok(()));
    let outside = [
        "../outside.yaml",
        "PLACE/outside.yaml",
        "a/../../outside.yaml",
        "",
        "link.yaml",
    ];
    for file in outside {
        let error = agent_in(file).await.unwrap_err();
        assert!(
            error.contains("outside of the allowed folder"),
            "{file}: {error}"
        );
    }
    let error = agent_in("missing.yaml").await.unwrap_err();
    assert!(error.contains("not found"), "{error}");
}

/// The key of a definition reaches only the function of the program.
#[test]
fn a_key_is_in_no_text_and_no_log() {
    let logs = Logs::start();
    let environment = Environment::empty().with("MODEL_KEY", SECRET);
    let allowed = AllowedValues::none().allow(&environment, ["MODEL_KEY"]);
    let definition = json!({
        "kind": "Prompt",
        "name": "test",
        "unknown": SECRET,
        "model": {
            "id": "model",
            "provider": "Own",
            "connection": {"kind": "key", "endpoint": "https://model.example", "apiKey": "=Env.MODEL_KEY"},
        },
    });
    let definition = definition.into();
    let factory = AgentFactory::new().allowed_values(allowed);
    let reads_all = factory.clone().provider("Own", |request| {
        assert_eq!(request.key().unwrap().expose(), SECRET);
        assert!(!format!("{request:?}").contains(SECRET));
        assert_eq!(request.endpoint(), Some("https://model.example"));
        Ok(Arc::new(FakeClient::default()))
    });
    let agent = reads_all.agent_from_value(&definition).unwrap();
    // A client that does not read the key would work without it, so this is an error.
    let ignores = factory.provider("Own", |_| Ok(Arc::new(FakeClient::default())));
    let error = ignores.agent_from_value(&definition).unwrap_err();
    assert!(error.to_string().contains("API key-based"), "{error}");
    let shown = format!(
        "{agent:?} {ignores:?} {reads_all:?} {error:?} {:?}",
        logs.lines()
    );
    assert!(!shown.contains(SECRET), "{shown}");
}

/// A value of the environment and a text of a person are in the state, and in no log and no `Debug`.
#[tokio::test]
async fn values_of_a_workflow_are_in_no_log() {
    let logs = Logs::start();
    let environment = Environment::empty().with("TOKEN", SECRET);
    let allowed = AllowedValues::none().allow(&environment, ["TOKEN"]);
    let factory = WorkflowFactory::new().allowed_values(allowed);
    let shown = format!("{factory:?}");
    let actions = json!([
        {"kind": "SetVariable", "variable": "Local.token", "value": "=Env.TOKEN"},
        {"kind": "InvokeFunctionTool", "functionName": "missing", "arguments": {"token": "=Local.token"},
         "output": {"result": "Local.result"}},
        {"kind": "SetVariable", "variable": "Local.wrong", "value": "=Local.token - 1"},
    ]);
    let flow = Flow::with(factory, json!({"actions": actions}));
    let error = flow.try_run(SECRET.to_owned()).await.err().unwrap();
    let shown = format!(
        "{shown} {error} {error:?} {:?} {:?}",
        flow.workflow,
        logs.lines()
    );
    assert!(!shown.contains(SECRET), "{shown}");
}

#[tokio::test]
async fn a_broken_message_is_an_error_without_its_text() {
    let parts = json!([{"type": "text", "text": "x", "annotations": SECRET, "additional_properties": SECRET}]);
    let flow = Flow::of(json!([
        {"kind": "CopyConversationMessages", "messages": [{"role": "user", "contents": parts}]},
    ]));
    let error = flow.try_run("x".to_owned()).await.err().unwrap();
    let shown = format!("{error} {error:?}");
    assert!(
        shown.contains("not valid") && !shown.contains(SECRET),
        "{shown}"
    );
}

/// The names of Python and of JSON lead to the same options, and an unknown one goes to the service as it is.
#[tokio::test]
async fn options_have_the_same_effect_in_each_way_to_write_them() {
    for options in [
        json!({"maxOutputTokens": 7, "topP": 0.5, "stopSequences": ["x"], "own_option": 1}),
        json!({"max_output_tokens": 7, "top_p": 0.5, "stop_sequences": ["x"], "own_option": 1}),
        json!({"additionalProperties": {"max_tokens": 7, "top_p": 0.5, "stop": "x", "own_option": 1}}),
    ] {
        let client = FakeClient::default();
        let factory = AgentFactory::new().client(client.clone());
        let definition = json!({"kind": "Prompt", "name": "test", "model": {"options": options}});
        let agent = factory.agent_from_value(&definition.into()).unwrap();
        in_time(agent.run("x")).await.unwrap();
        let requests = client.requests();
        let sent = &requests.first().unwrap().options;
        assert_eq!(sent.max_tokens, Some(7), "{options}");
        assert_eq!(sent.top_p, Some(0.5), "{options}");
        assert_eq!(
            sent.stop.as_deref(),
            Some(["x".to_owned()].as_slice()),
            "{options}"
        );
        assert_eq!(sent.extra["own_option"], 1, "{options}");
    }
}

/// Threads of a server have 2 MiB for their stack. The deepest formula needs less than half of it, also without the optimizer.
#[test]
fn a_deep_formula_needs_a_small_stack() {
    let deep = |open: &str, inner: &str, close: &str| {
        let levels = 60;
        format!("{}{inner}{}", open.repeat(levels), close.repeat(levels))
    };
    for formula in [
        deep("(", "1", ")"),
        deep("Abs(", "1", ")"),
        deep("Concatenate(", "1", ")"),
        deep("IfError(1/0, ", "1", ")"),
        deep("AddColumns(", "[1]", ", a, 1)"),
        deep("Summarize([1], Value, ", "1", " As x)"),
        deep("With({a: 1}, ", "1", ")"),
        deep("ForAll([1], ", "1", ")"),
        deep("Sort([1], ", "1", ")"),
        deep("{a: ", "1", "}"),
        deep("[", "1", "]"),
    ] {
        // An overflow ends the whole program, so this line is the only one that says where.
        let start: String = formula.chars().take(40).collect();
        println!("{start}");
        let run = move || {
            let formula = agent_framework_declarative::Formula::parse(&formula).unwrap();
            let _ = formula.evaluate(&agent_framework_declarative::Record::new());
        };
        let thread = std::thread::Builder::new().stack_size(1024 * 1024);
        thread.spawn(run).unwrap().join().unwrap();
    }
}
