//! `ExecuteCodeFunctionTests.cs`

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ToolContext, ToolError};
use agent_framework_hyperlight::parts::instructions;
use agent_framework_hyperlight::{AllowedDomain, FileMount, HyperlightOptions, execute_code};
use serde_json::{Value, json};

use crate::common::{Fake, compute, details, execute, said, turn_of, with_tools};

#[test]
fn standalone_function_captures_configured_capabilities_and_exposes_approval() {
    let folder = tempfile::tempdir().unwrap();
    let host = folder.path().join("host-data.csv");
    std::fs::write(&host, "1").unwrap();
    let domain = AllowedDomain::new("https://example.com").unwrap();
    let options = HyperlightOptions {
        workspace_root: Some(folder.path().to_owned()),
        file_mounts: vec![FileMount::new(&host, "/input/data.csv").unwrap()],
        allowed_domains: vec![domain.with_methods(["GET"]).unwrap()],
        ..with_tools(vec![compute().needs_approval()])
    };
    let sandboxes = Fake::new(|_, _| Ok(said(""))).sandboxes();
    let function = execute_code(sandboxes, options).unwrap();
    let text = &function.spec().description;
    assert_eq!(function.name(), "execute_code");
    for part in [
        "- `compute`:",
        "- `/input/data.csv`",
        "Read files from `/input`.",
        "- `example.com`: GET.",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    assert!(!text.contains("host-data.csv"));
    assert!(!text.contains(folder.path().to_str().unwrap()));
    assert!(instructions(true, false).contains("call_tool"));
    assert!(function.spec().needs_approval);
}

#[tokio::test]
async fn standalone_function_dispose_twice_rejects_further_use_async() {
    let sandboxes = Fake::new(|_, _| Ok(said(""))).sandboxes();
    let function = execute_code(sandboxes.clone(), HyperlightOptions::default()).unwrap();
    sandboxes.close().await;
    sandboxes.close().await;
    let contents = execute(&function, "code").await;
    let text = "The sandboxes are closed, so the code did not run.";
    assert_eq!(details(&contents), Some(text));
}

#[tokio::test]
async fn execute_code_functions_advertise_required_code_and_reject_missing_or_blank_input_async() {
    let fake = Fake::new(|_, _| Ok(said("")));
    let sandboxes = fake.sandboxes();
    let provider = crate::common::provider(&sandboxes, HyperlightOptions::default());
    let alone = execute_code(sandboxes, HyperlightOptions::default()).unwrap();
    for function in [turn_of(&provider).await.tools[0].clone(), alone] {
        let schema = &function.spec().parameters;
        assert_eq!(schema["properties"]["code"]["type"], "string");
        assert_eq!(schema["required"], json!(["code"]));
        for code in [None, Some(Value::Null), Some(json!(" ")), Some(json!(1))] {
            let arguments = code.map(|code| ("code".to_owned(), code));
            let arguments = JsonMap::from_iter(arguments);
            let error = function.invoke(arguments, ToolContext::default()).await;
            assert!(
                matches!(error, Err(ToolError::InvalidArguments(_))),
                "{error:?}"
            );
        }
    }
    assert!(fake.setups().is_empty());
}
