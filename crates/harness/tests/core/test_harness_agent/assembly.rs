//! Which parts are there, and what a program can change.

use std::process::Command;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{Agent as _, BoxFuture, ContextProvider, Session, Turn};
use agent_framework_harness::agent::DEFAULT_INSTRUCTIONS;
use agent_framework_harness::files::{FileStore, MemoryFileStore};
use agent_framework_harness::mode::Notice;
use agent_framework_harness::{FileAccessProvider, ModeProvider};
use agent_framework_testkit::{FakeClient, tool};
use serde_json::json;

use crate::harness::{bare, harness, ids, instructions, of, offered, talk};
use crate::talk::{Talk, call};

/// The parts that are there without a word of the program.
const DEFAULTS: [&str; 5] = [
    "in_memory",
    "compaction",
    "todo",
    "agent_mode",
    "file_memory",
];

#[test]
fn test_create_harness_agent_with_defaults() {
    let agent = harness().build().unwrap();
    assert!(!agent.info().id.is_empty());
}

#[test]
fn test_create_harness_agent_includes_all_default_providers() {
    assert_eq!(ids(&harness().build().unwrap()), DEFAULTS);
}

#[test]
fn test_create_harness_agent_disable_todo() {
    let agent = harness().without_todo().build().unwrap();
    assert!(!ids(&agent).contains(&"todo"));
}

#[test]
fn test_create_harness_agent_disable_mode() {
    let agent = harness().without_modes().build().unwrap();
    assert!(!ids(&agent).contains(&"agent_mode"));
}

#[test]
fn test_create_harness_agent_disable_file_memory() {
    let agent = harness().without_file_memory().build().unwrap();
    assert!(!ids(&agent).contains(&"file_memory"));
}

#[tokio::test]
async fn test_create_harness_agent_with_replacement_mode_tool() {
    let provider = ModeProvider::new().with_id("ui_mode").without_mode_set();
    let modes = provider.modes().clone();
    let session = Session::new();
    let (own, known) = (session.clone(), modes.clone());
    let update = tool("update_mode", &["mode"], move |arguments| {
        let mode = arguments["mode"].as_str().unwrap().to_owned();
        known.change(&own, &mode, Notice::None).unwrap()
    });
    let talk = Talk {
        session,
        ..talk(|harness| {
            harness.modes(provider).agent(|agent| {
                let agent = agent.tools(update);
                agent.instructions("Use update_mode for approved mode changes.")
            })
        })
    };
    talk.says("ok").goes("Start planning").await;
    assert_eq!(offered(&talk.client), ["update_mode", "mode_get"]);
    let first = instructions(&talk.client);
    assert!(first.contains("Use update_mode for approved mode changes."));
    assert!(!first.contains("mode_set"), "{first}");

    talk.calls([call("1", "update_mode", json!({"mode": "execute"}))]);
    talk.says("changed").goes("Work now").await;
    assert_eq!(modes.current(&talk.session).unwrap(), "execute");

    talk.says("ok").goes("Continue").await;
    let text = "You are currently operating in the execute mode.";
    assert!(instructions(&talk.client).contains(text));
    let request = talk.last_request();
    assert!(
        !request
            .iter()
            .any(|message| message.text().contains("Mode changed"))
    );
}

#[tokio::test]
async fn test_create_harness_agent_file_access_is_opt_in() {
    let agent = harness().build().unwrap();
    assert!(!ids(&agent).contains(&"file_access"));
    assert!(ids(&agent).contains(&"file_memory"));

    let store = Arc::new(MemoryFileStore::new());
    let files = FileAccessProvider::new(store);
    let agent = harness().file_access(files).build().unwrap();
    assert!(ids(&agent).contains(&"file_access"));
}

#[tokio::test]
async fn test_create_harness_agent_uses_custom_file_stores() {
    let memory = Arc::new(MemoryFileStore::new());
    let shared = Arc::new(MemoryFileStore::new());
    let (own, files) = (Arc::clone(&memory) as _, Arc::clone(&shared) as _);
    let talk = talk(|harness| {
        let files = FileAccessProvider::new(files).without_write_approval();
        harness.file_memory_store(own).file_access(files)
    });
    let file = |name| json!({"file_name": name, "content": "text"});
    talk.calls([
        call("1", "file_memory_write", file("note.md")),
        call("2", "file_access_write", file("shared.md")),
    ]);
    talk.says("done").goes("Write both").await;
    let folder = talk.session.id().to_owned();
    assert_eq!(
        memory
            .read(&format!("{folder}/note.md"))
            .await
            .unwrap()
            .as_deref(),
        Some("text")
    );
    assert_eq!(
        shared.read("shared.md").await.unwrap().as_deref(),
        Some("text")
    );
}

#[tokio::test]
async fn test_create_harness_agent_file_access_approval_opt_outs() {
    let store: Arc<dyn FileStore> = Arc::new(MemoryFileStore::new());
    for asks in [true, false] {
        let store = Arc::clone(&store);
        let talk = talk(|harness| {
            let mut files = FileAccessProvider::new(store);
            if !asks {
                files = files.without_read_approval().without_write_approval();
            }
            harness.file_access(files)
        });
        talk.calls([
            call("1", "file_access_ls", json!({})),
            call(
                "2",
                "file_access_write",
                json!({"file_name": "a.md", "content": "text"}),
            ),
        ]);
        let played = talk.says("done").run("Go").await;
        assert_eq!(played.requests().is_empty(), !asks);
    }
}

#[tokio::test]
async fn test_create_harness_agent_file_access_session_scoped_flag() {
    for is_scoped in [false, true] {
        let store = Arc::new(MemoryFileStore::new());
        let files = FileAccessProvider::new(Arc::clone(&store) as _).without_write_approval();
        let files = if is_scoped {
            files.session_scoped()
        } else {
            files
        };
        let talk = talk(|harness| harness.file_access(files));
        let file = json!({"file_name": "a.md", "content": "text"});
        talk.calls([call("1", "file_access_write", file)]);
        talk.says("done").goes("Go").await;
        assert_eq!(store.read("a.md").await.unwrap().is_some(), !is_scoped);
    }
}

/// The working directory belongs to the whole process, so the test starts itself again in another one.
#[tokio::test]
async fn test_create_harness_agent_default_file_stores_are_filesystem() {
    const CHILD: &str = "HARNESS_WRITES_A_NOTE";
    if std::env::var_os(CHILD).is_some() {
        let client = FakeClient::default();
        let agent = of(&client).without_web_search().build().unwrap();
        let talk = Talk {
            agent,
            client,
            session: Session::with_id("one"),
            is_streamed: false,
        };
        let note = json!({"file_name": "note.md", "content": "text"});
        talk.calls([call("1", "file_memory_write", note)]);
        talk.says("done").goes("Write").await;
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let name = std::thread::current().name().unwrap().to_owned();
    let child = Command::new(std::env::current_exe().unwrap())
        .args([&name, "--exact"])
        .env(CHILD, "1")
        .current_dir(folder.path())
        .output();
    let output = child.unwrap();
    assert!(output.status.success(), "{output:?}");
    let note = folder.path().join("agent-file-memory/one/note.md");
    assert_eq!(std::fs::read_to_string(note).unwrap(), "text");
}

/// The paths do not need to exist.
#[test]
fn test_create_harness_agent_skills_paths_adds_provider() {
    let agent = harness().skills_from(["./test-skills"]).build().unwrap();
    assert!(ids(&agent).contains(&"agent_skills"));
    assert!(!ids(&harness().build().unwrap()).contains(&"agent_skills"));
}

#[test]
fn test_create_harness_agent_skills_paths_sequence_of_paths() {
    let folder = tempfile::tempdir().unwrap();
    let paths = [folder.path().to_owned(), folder.path().join("sub")];
    let agent = harness().skills_from(paths).build().unwrap();
    assert!(ids(&agent).contains(&"agent_skills"));
}

#[test]
fn test_create_harness_agent_extra_context_providers() {
    struct Custom;
    impl ContextProvider for Custom {
        fn id(&self) -> &'static str {
            "custom"
        }

        fn before_run<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            Box::pin(std::future::ready(Ok(())))
        }
    }
    let agent = harness().agent(|agent| agent.provider(Custom));
    let agent = agent.build().unwrap();
    assert_eq!(ids(&agent)[..5], DEFAULTS);
    assert_eq!(ids(&agent)[5..], ["custom"]);
}

#[test]
fn test_create_harness_agent_custom_identity() {
    let agent = harness().agent(|agent| {
        let agent = agent.id("my-agent-id").name("my-agent");
        agent.description("A test agent")
    });
    let agent = agent.build().unwrap();
    let info = agent.info();
    assert_eq!(&*info.id, "my-agent-id");
    assert_eq!(info.name.as_deref(), Some("my-agent"));
    assert_eq!(info.description.as_deref(), Some("A test agent"));
}

/// The instructions of an agent without another part that writes some.
async fn text_of(harness_text: Option<&str>, agent_text: Option<&'static str>) -> String {
    let client = FakeClient::default();
    let mut harness = bare(&client);
    if let Some(text) = harness_text {
        harness = harness.harness_instructions(text);
    }
    if let Some(text) = agent_text {
        harness = harness.agent(move |agent| agent.instructions(text));
    }
    let talk = Talk {
        agent: harness.build().unwrap(),
        client,
        session: Session::new(),
        is_streamed: false,
    };
    talk.goes("hello").await;
    instructions(&talk.client)
}

#[tokio::test]
async fn test_default_instructions() {
    assert_eq!(text_of(None, None).await, DEFAULT_INSTRUCTIONS.trim());
}

#[tokio::test]
async fn test_custom_agent_instructions_appended() {
    let text = text_of(None, Some("Focus on code review.")).await;
    assert_eq!(
        text,
        format!("{DEFAULT_INSTRUCTIONS}\n\nFocus on code review.")
    );
}

#[tokio::test]
async fn test_empty_harness_instructions_uses_agent_only() {
    assert_eq!(
        text_of(Some(""), Some("Custom only.")).await,
        "Custom only."
    );
}
