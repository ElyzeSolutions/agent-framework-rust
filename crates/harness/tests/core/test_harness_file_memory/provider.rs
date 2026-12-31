//! The provider and the list of the notes.

use agent_framework_core::types::Role;
use agent_framework_core::{ContextProvider, Session, ToolError};
use agent_framework_harness::FileMemoryProvider;
use agent_framework_harness::files::FileError;
use serde_json::json;

use super::{delete, memory, notes, read, save};
use crate::stores::{Call, Changed, shared, text, write};
use crate::support::{call, instructions, messages, names, try_call, turn};

fn session() -> Session {
    Session::with_id("session-1")
}

#[tokio::test]
async fn test_provider_registers_tools_and_instructions() {
    let turn = notes(memory()).await;
    let expected = [
        "write",
        "read",
        "delete",
        "ls",
        "grep",
        "replace",
        "replace_lines",
    ];
    let expected = expected.map(|name| format!("file_memory_{name}"));
    assert_eq!(names(&turn), expected);
    assert!(turn.tools.iter().all(|tool| !tool.spec().needs_approval));
    assert!(instructions(&turn).starts_with("## File Based Memory\n"));
}

#[test]
fn test_provider_uses_default_source_id() {
    let provider = FileMemoryProvider::new(memory());
    assert_eq!(provider.id(), "file_memory");
}

#[tokio::test]
async fn test_provider_accepts_custom_instructions() {
    let own = "custom memory banner";
    let provider = FileMemoryProvider::new(memory()).with_instructions(own);
    let turn = turn(&provider, &session()).await;
    assert_eq!(instructions(&turn), own);
}

#[tokio::test]
async fn test_index_is_rebuilt_and_injected_on_next_run() {
    let store = memory();
    let provider = FileMemoryProvider::new(shared(&store)).with_scope("user-1");
    let first = turn(&provider, &session()).await;
    assert_eq!(first.context().len(), 0);
    let file = json!({"file_name": "arch.md", "content": "x", "description": "architecture"});
    call(&first, "file_memory_write", file).await;
    save(&first, "todo.md", "y").await;
    let index = "# Memory Index\n\n- **arch.md**: architecture\n- **todo.md**\n";
    assert_eq!(text(&*store, "user-1/memories.md").await, index);

    let next = turn(&provider, &Session::with_id("ignored")).await;
    let [(id, list)] = next.context() else {
        panic!("There is not one list of messages.");
    };
    assert_eq!(&**id, FileMemoryProvider::ID);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].role, Role::USER);
    assert!(list[0].text().ends_with(index));
}

#[tokio::test]
async fn test_index_caps_entries_at_max() {
    let store = memory();
    let turn = notes(shared(&store)).await;
    for number in 0..55 {
        save(&turn, &format!("memory-{number:03}.md"), "x").await;
    }
    let index = text(&*store, "session-1/memories.md").await;
    let entries = index.lines().filter(|line| line.starts_with("- "));
    assert_eq!(entries.count(), 50);
}

#[tokio::test]
async fn test_before_run_skips_injection_when_index_unreadable() {
    let inner = memory();
    write(&*inner, "user-1/memories.md", "# Memory Index\n").await;
    let store = Changed::asking(inner, |call, path| async move {
        if call == Call::Read && path.ends_with("memories.md") {
            return Err(FileError::Refused("corrupt index".to_owned()));
        }
        Ok(())
    });
    let provider = FileMemoryProvider::new(store).with_scope("user-1");
    let turn = turn(&provider, &session()).await;
    assert_eq!(messages(&turn).len(), 0);
    assert_eq!(turn.tools.len(), 7);
}

#[tokio::test]
async fn test_tools_surface_path_validation_errors() {
    let turn = notes(memory()).await;
    let written = save(&turn, "../escape.md", "x").await;
    assert!(written.starts_with("Could not write"));
    let text = read(&turn, "/rooted.md").await;
    assert!(text.starts_with("Could not read"));
    let deleted = delete(&turn, "../escape.md").await;
    assert!(deleted.starts_with("Could not delete"));
}

#[tokio::test]
async fn test_tools_surface_store_value_errors() {
    let store = Changed::asking(memory(), |call, _| async move {
        Err(FileError::Refused(format!("boom-{call:?}")))
    });
    let turn = notes(store).await;
    let written = save(&turn, "plan.md", "x").await;
    assert_eq!(written, "Could not write file 'plan.md': boom-Write");
    let text = read(&turn, "plan.md").await;
    assert_eq!(text, "Could not read file 'plan.md': boom-Read");
    let deleted = delete(&turn, "plan.md").await;
    assert_eq!(deleted, "Could not delete file 'plan.md': boom-Delete");
}

#[tokio::test]
async fn test_search_propagates_invalid_regex() {
    let turn = notes(memory()).await;
    let pattern = json!({"regex_pattern": "[unclosed"});
    let error = try_call(&turn, "file_memory_grep", pattern).await;
    assert!(matches!(error, Err(ToolError::InvalidArguments(_))));
}
