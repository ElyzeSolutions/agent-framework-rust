//! No session reaches the notes of another one.

use std::collections::BTreeSet;

use agent_framework_core::{Session, Turn};
use agent_framework_harness::FileMemoryProvider;
use serde_json::json;

use super::{delete, list, memory, read, save};
use crate::identifiers::COLLIDING;
use crate::support::{call, call_json, turn};

async fn run(provider: &FileMemoryProvider, session: &str) -> Turn {
    turn(provider, &Session::with_id(session)).await
}

/// All ids have their own folder, also on a disk that treats large and small letters as the same.
fn are_different(folder: impl Fn(&str) -> String) {
    let folders = COLLIDING.iter().map(|id| folder(id).to_lowercase());
    let folders: BTreeSet<_> = folders.collect();
    assert_eq!(folders.len(), COLLIDING.len());
}

#[tokio::test]
async fn test_scope_isolates_memories_across_sessions() {
    let provider = FileMemoryProvider::new(memory());
    save(&run(&provider, "session-a").await, "a.md", "from a").await;
    assert_eq!(list(&run(&provider, "session-b").await).await, json!([]));
    let own = list(&run(&provider, "session-a").await).await;
    assert_eq!(own[0]["name"], "a.md");
}

#[tokio::test]
async fn test_explicit_scope_shares_memories_across_sessions() {
    let provider = FileMemoryProvider::new(memory()).with_scope("shared");
    save(&run(&provider, "session-a").await, "shared.md", "v").await;
    let notes = list(&run(&provider, "session-b").await).await;
    assert_eq!(notes[0]["name"], "shared.md");
}

#[test]
fn test_colliding_session_ids_resolve_to_distinct_working_folders() {
    let provider = FileMemoryProvider::new(memory());
    are_different(|id| provider.folder(id).unwrap());
}

#[test]
fn test_colliding_scopes_resolve_to_distinct_working_folders() {
    are_different(|scope| {
        let provider = FileMemoryProvider::new(memory()).with_scope(scope);
        provider.folder("session-1").unwrap()
    });
}

#[tokio::test]
async fn test_colliding_session_cannot_read_write_or_delete_victim_memory() {
    for attacker in [
        "customer-42/",
        "customer-42//",
        "customer-42\\",
        " customer-42 ",
        "customer-42/.",
    ] {
        let provider = FileMemoryProvider::new(memory());
        let victim = run(&provider, "customer-42").await;
        let secret = "VICTIM_TOKEN=demo-secret";
        save(&victim, "secret.md", secret).await;

        let attacker = run(&provider, attacker).await;
        assert_eq!(list(&attacker).await, json!([]));
        let pattern = json!({"regex_pattern": "VICTIM"});
        let found = call_json(&attacker, "file_memory_grep", pattern).await;
        assert_eq!(found, json!([]));
        assert!(!read(&attacker, "secret.md").await.contains("demo-secret"));

        save(&attacker, "secret.md", "ATTACKER_REPLACED_MEMORY").await;
        let replace = json!({
            "file_name": "secret.md", "old_string": "ATTACKER", "new_string": "OVERWRITTEN",
        });
        call(&attacker, "file_memory_replace", replace).await;
        let edits = json!([{"line_number": 1, "new_line": "CLOBBERED\n"}]);
        let lines = json!({"file_name": "secret.md", "edits": edits});
        call(&attacker, "file_memory_replace_lines", lines).await;
        delete(&attacker, "secret.md").await;

        let victim = run(&provider, "customer-42").await;
        let notes = list(&victim).await;
        assert_eq!(notes.as_array().unwrap().len(), 1);
        assert_eq!(notes[0]["name"], "secret.md");
        assert_eq!(read(&victim, "secret.md").await, secret);
    }
}
