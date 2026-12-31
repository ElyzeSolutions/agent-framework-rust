use agent_framework_core::{ContextProvider, Instructions, Turn};
use agent_framework_tools::code_act::{CodeActOptions, CodeActProvider, FileMount, MountMode};
use tempfile::tempdir;

use crate::code::{python, unchecked};
use crate::sample::tool;

fn provider() -> CodeActProvider {
    CodeActProvider::new(python(), unchecked()).unwrap()
}

#[tokio::test]
async fn provide_ai_context_async_returns_execute_code_tool_and_instructions_async() {
    let mut turn = Turn::default();
    provider().before_run(&mut turn).await.unwrap();
    let ([tool], [Instructions::Text(text)]) =
        (turn.tools.as_slice(), turn.instructions.as_slice())
    else {
        panic!("not one tool and one text");
    };
    assert_eq!(tool.name(), "execute_code");
    assert!(text.contains("execute_code"));
}

#[test]
fn add_and_remove_tools_round_trips() {
    let provider = provider();
    provider.add_tools([tool("ping", "")]).unwrap();
    assert_eq!(provider.tools()[0].name(), "ping");
    provider.remove_tools(&["other"]).unwrap();
    assert_eq!(provider.tools().len(), 1);
    provider.remove_tools(&["ping"]).unwrap();
    assert!(provider.tools().is_empty());
}

#[test]
fn add_and_remove_file_mounts_round_trips() {
    let folder = tempdir().unwrap();
    let provider = provider();
    let mount = FileMount::new(folder.path(), "/app/data").unwrap();
    provider.add_file_mounts([mount.clone()]).unwrap();
    assert_eq!(provider.file_mounts(), [mount]);
    provider.remove_file_mounts(&["/app//data/"]).unwrap();
    assert_eq!(provider.file_mounts(), Vec::new());
}

#[test]
fn constructor_registers_configured_mounts_by_normalized_path() {
    let folder = tempdir().unwrap();
    let second = FileMount::new(folder.path(), "/input/data").unwrap();
    let second = second.with_mode(MountMode::ReadOnly).with_write_limit(256);
    let options = CodeActOptions {
        file_mounts: vec![
            FileMount::new(folder.path(), "/input//data").unwrap(),
            second.clone(),
        ],
        ..CodeActOptions::default()
    };
    let provider = CodeActProvider::new(python(), options).unwrap();
    assert_eq!(provider.file_mounts(), [second]);
}

#[test]
fn clear_methods_empty_state() {
    let folder = tempdir().unwrap();
    let provider = provider();
    provider.add_tools([tool("a", ""), tool("b", "")]).unwrap();
    let mounts = ["/m/1", "/m/2"].map(|path| FileMount::new(folder.path(), path).unwrap());
    provider.add_file_mounts(mounts).unwrap();
    assert_eq!(
        (provider.tools().len(), provider.file_mounts().len()),
        (2, 2)
    );
    provider.clear_tools().unwrap();
    provider.clear_file_mounts().unwrap();
    assert!(provider.tools().is_empty() && provider.file_mounts().is_empty());
}
