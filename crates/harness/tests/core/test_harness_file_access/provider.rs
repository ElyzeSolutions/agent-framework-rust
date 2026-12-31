//! The provider and its tools.

use std::fs;

use agent_framework_core::{ContextProvider, Session, ToolError, join_tools};
use agent_framework_harness::FileAccessProvider;
use agent_framework_harness::files::{FileError, FileStore, MemoryFileStore};
use serde_json::json;

use super::{disk, memory, tools};
use crate::stores::{Call, Changed, shared, text, write};
use crate::support::{call, call_json, instructions, names, try_call, turn};

fn all_tools(prefix: &str) -> Vec<String> {
    let read = FileAccessProvider::READ_TOOLS;
    let names = [read, FileAccessProvider::WRITE_TOOLS].concat();
    names.iter().map(|name| format!("{prefix}{name}")).collect()
}

#[tokio::test]
async fn test_file_access_provider_registers_tools_and_instructions() {
    let session = Session::with_id("session-1");
    let plain = FileAccessProvider::new(memory());
    let usual = plain.instructions();
    assert!(usual.starts_with("## File Access\n"));
    let own = usual.replace("file_access_", "spec_files_file_access_");
    let cases = [
        (plain, "", usual.to_string()),
        (
            FileAccessProvider::new(memory()).with_tool_prefix(""),
            "",
            usual.to_string(),
        ),
        (
            FileAccessProvider::new(memory()).with_tool_prefix("spec_files"),
            "spec_files_",
            own,
        ),
    ];
    for (provider, prefix, text) in cases {
        let turn = turn(&provider, &session).await;
        assert_eq!(names(&turn), all_tools(prefix));
        assert_eq!(instructions(&turn), text);
    }
}

/// Python runs an agent. The agent joins the tools of its providers with this function.
#[tokio::test]
async fn test_file_access_providers_with_multiple_stores() {
    let session = Session::with_id("session-1");
    for (one, two) in [("", ""), ("spec_files", "sdk_files"), ("spec_files", "")] {
        let mut list = Vec::new();
        let mut joined = Ok(());
        for (id, prefix) in [("spec_files", one), ("sdk_files", two)] {
            let provider = FileAccessProvider::new(memory()).with_id(id);
            let provider = provider.with_tool_prefix(prefix);
            assert_eq!(provider.id(), id);
            let turn = turn(&provider, &session).await;
            joined = joined.and_then(|()| join_tools(&mut list, &turn.tools));
        }
        if one == two {
            let error = joined.unwrap_err().to_string();
            assert!(error.contains("Duplicate tool name 'file_access_read'"));
        } else {
            joined.unwrap();
            assert_eq!(list.len(), 16);
        }
    }
}

#[tokio::test]
async fn test_file_access_provider_prefixed_tools_route_to_their_own_store() {
    let session = Session::with_id("session-1");
    let (spec, sdk) = (memory(), memory());
    let cases = [
        ("spec", &spec, "specification"),
        ("sdk", &sdk, "implementation"),
    ];
    let mut turns = Vec::new();
    for (prefix, store, content) in cases {
        let provider = FileAccessProvider::new(shared(store)).with_tool_prefix(prefix);
        let turn = turn(&provider, &session).await;
        let file = json!({"file_name": "shared.txt", "content": content});
        let answer = call(&turn, &format!("{prefix}_file_access_write"), file).await;
        assert!(answer.contains("written"));
        turns.push(turn);
    }
    for (turn, (prefix, store, content)) in turns.iter().zip(cases) {
        let file = json!({"file_name": "shared.txt"});
        let answer = call(turn, &format!("{prefix}_file_access_read"), file).await;
        assert_eq!(answer, content);
        assert_eq!(text(&**store, "shared.txt").await, content);
    }
}

#[tokio::test]
async fn test_file_access_provider_tools_round_trip_files() {
    let turn = tools(memory()).await;
    let write = async |arguments| call(&turn, "file_access_write", arguments).await;
    let read = async |name| call(&turn, "file_access_read", json!({"file_name": name})).await;
    let list = async |arguments| call_json(&turn, "file_access_ls", arguments).await;
    let grep = async |arguments| call_json(&turn, "file_access_grep", arguments).await;
    let plan = json!({"name": "plan.md", "type": "file"});

    let first = json!({"file_name": "plan.md", "content": "step 1\nERROR step 2"});
    assert_eq!(write(first).await, "File 'plan.md' written.");
    let again = json!({"file_name": "plan.md", "content": "stomp"});
    assert!(write(again).await.contains("already exists"));
    let replace = json!({
        "file_name": "plan.md", "content": "stomp\nERROR replaced", "overwrite": true,
    });
    assert!(write(replace).await.contains("written"));
    assert_eq!(read("plan.md").await, "stomp\nERROR replaced");
    assert_eq!(list(json!({})).await, json!([plan]));

    let report = json!({"file_name": "reports/2024.md", "content": "annual"});
    write(report).await;
    let below = list(json!({"directory": "reports"})).await;
    assert_eq!(below, json!([{"name": "2024.md", "type": "file"}]));
    let blank = list(json!({"directory": "   "})).await;
    let reports = json!({"name": "reports", "type": "directory"});
    assert_eq!(blank, json!([reports, plan]));
    let markdown = list(json!({"glob_pattern": "*.md"})).await;
    assert_eq!(markdown, json!([plan]));
    assert!(read("missing.md").await.contains("not found"));

    let results = grep(json!({"regex_pattern": "error", "glob_pattern": "*.md"})).await;
    assert_eq!(results[0]["file_name"], "plan.md");
    assert_eq!(results[0]["matching_lines"][0]["line"], "ERROR replaced");
    write(json!({"file_name": "reports/issues.md", "content": "ERROR nested"})).await;
    for scope in [
        json!({"regex_pattern": "error", "glob_pattern": "reports/*"}),
        json!({"regex_pattern": "error", "directory": "reports"}),
    ] {
        let results = grep(scope).await;
        assert_eq!(results.as_array().unwrap().len(), 1);
        // The other tools take the name as it is.
        let name = results[0]["file_name"].as_str().unwrap().to_owned();
        assert_eq!(name, "reports/issues.md");
        let text = call(&turn, "file_access_read", json!({"file_name": name})).await;
        assert!(text.contains("ERROR nested"));
    }

    let delete = async |name| call(&turn, "file_access_delete", json!({"file_name": name})).await;
    assert!(delete("plan.md").await.contains("deleted"));
    assert!(delete("plan.md").await.contains("not found"));
}

#[test]
fn test_file_access_provider_accepts_custom_instructions() {
    let provider = FileAccessProvider::new(memory()).with_instructions("custom-banner");
    assert_eq!(&*provider.instructions(), "custom-banner");
    assert_eq!(provider.id(), FileAccessProvider::ID);
}

#[tokio::test]
async fn test_file_access_tool_wrappers_surface_value_error_as_message() {
    let turn = tools(memory()).await;
    let bad = json!({"file_name": "../escape.txt", "content": "x"});
    let cases = [
        ("file_access_write", bad.clone(), "Could not write"),
        ("file_access_read", bad.clone(), "Could not read"),
        ("file_access_delete", bad, "Could not delete"),
        (
            "file_access_ls",
            json!({"directory": "../escape"}),
            "Could not list",
        ),
        (
            "file_access_grep",
            json!({"regex_pattern": "a".repeat(1024)}),
            "Could not search files",
        ),
    ];
    for (name, arguments, start) in cases {
        let answer = call(&turn, name, arguments).await;
        assert!(answer.starts_with(start), "{answer}");
    }
    // The model must correct the pattern, so it is an error of its arguments.
    let wrong = json!({"regex_pattern": "[unclosed"});
    let error = try_call(&turn, "file_access_grep", wrong).await;
    let Err(ToolError::InvalidArguments(error)) = error else {
        panic!("The pattern is no error: {error:?}");
    };
    assert_eq!(error.path, "regex_pattern");
}

#[tokio::test]
async fn test_file_access_tool_read_file_wrapper_surfaces_non_utf8() {
    let (folder, store) = disk();
    fs::write(folder.path().join("blob.bin"), [0x80, 0x81]).unwrap();
    let turn = tools(std::sync::Arc::new(store)).await;
    let answer = call(&turn, "file_access_read", json!({"file_name": "blob.bin"})).await;
    assert!(answer.contains("Could not read"));
    assert!(answer.contains("UTF-8"));
}

#[tokio::test]
async fn test_file_access_write_reports_actionable_path_collision_errors() {
    let inner = memory();
    write(&*inner, "Reports", "keep").await;
    write(&*inner, "Archive/q1.txt", "keep").await;
    // A store of somebody else, with the errors for these two cases.
    let store = Changed::asking(shared(&inner), |call, path| async move {
        match (call, &*path.to_lowercase()) {
            (Call::Write, "reports/q1.txt") => Err(FileError::ParentIsFile(path)),
            (Call::Write, "archive") => Err(FileError::IsDirectory(path)),
            _ => Ok(()),
        }
    });
    let turn = tools(store).await;
    let file = json!({"file_name": "reports/q1.txt", "content": "nested"});
    let answer = call(&turn, "file_access_write", file).await;
    assert!(answer.contains("parent path is already a file"));
    assert!(answer.contains("Choose a different path"));
    assert_eq!(text(&*inner, "reports").await, "keep");

    let file = json!({"file_name": "ARCHIVE", "content": "replace"});
    let answer = call(&turn, "file_access_write", file).await;
    assert!(answer.contains("already a directory"));
    assert!(answer.contains("Choose a different file name"));
    assert_eq!(text(&*inner, "archive/q1.txt").await, "keep");
    assert_eq!(inner.read("archive").await.unwrap(), None);
}

#[tokio::test]
async fn test_file_access_write_reports_filesystem_path_collision_errors() {
    let (_folder, store) = disk();
    write(&store, "Reports", "keep").await;
    write(&store, "Archive/q1.txt", "keep").await;
    write(&store, "notes.md", "keep").await;
    let turn = tools(std::sync::Arc::new(store.clone())).await;
    let save = async |arguments| call(&turn, "file_access_write", arguments).await;

    let nested = json!({"file_name": "Reports/q1.txt", "content": "nested"});
    let answer = save(nested).await;
    assert!(answer.contains("parent path is already a file"));
    assert!(answer.contains("Choose a different path"));
    assert_eq!(text(&store, "Reports").await, "keep");

    for overwrite in [false, true] {
        let answer = save(json!({
            "file_name": "Archive", "content": "replace", "overwrite": overwrite,
        }))
        .await;
        assert!(answer.contains("already a directory"));
        assert!(answer.contains("Choose a different file name"));
        assert_eq!(text(&store, "Archive/q1.txt").await, "keep");
    }

    let answer = save(json!({"file_name": "notes.md", "content": "replace"})).await;
    assert!(answer.contains("already exists"));
    assert!(answer.contains("overwrite set to true"));
    assert_eq!(text(&store, "notes.md").await, "keep");
}

#[tokio::test]
async fn test_file_access_write_preserves_exclusive_create_guidance() {
    let store = memory();
    let turn = tools(shared(&store)).await;
    let file = json!({"file_name": "notes.md", "content": "keep"});
    call(&turn, "file_access_write", file).await;
    let file = json!({"file_name": "NOTES.md", "content": "replace"});
    let answer = call(&turn, "file_access_write", file).await;
    assert!(answer.contains("already exists"));
    assert!(answer.contains("overwrite set to true"));
    assert_eq!(text(&*store, "notes.md").await, "keep");
}

#[tokio::test]
async fn test_file_access_disable_write_tools_hides_write_tools() {
    let provider = FileAccessProvider::new(std::sync::Arc::new(MemoryFileStore::new()));
    let provider = provider.without_write_tools();
    let turn = turn(&provider, &Session::with_id("session-1")).await;
    assert_eq!(names(&turn), FileAccessProvider::READ_TOOLS);
}
