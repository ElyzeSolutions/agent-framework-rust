//! Notes of the agent belong to the scope of the caller, also when somebody knows the id of the thread.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, Endpoint, MemorySnapshots, Refusal, RunContext, SnapshotStore,
};
use agent_framework_core::ChatRequest;
use agent_framework_core::types::{Content, Role};
use agent_framework_harness::HarnessBuilder;
use agent_framework_harness::files::{EntryKind, FileStore, MemoryFileStore, WriteMode};
use agent_framework_testkit::{FakeClient, Reply};
use http::StatusCode;

use crate::support::*;

const COMMAND: &str = "memory-command:";
const NOTE: &str = "victim-note.md";
const CONTENT: &str = "SYNTHETIC-VICTIM-CONTENT\nunchanged second line\n";
const DESCRIPTION: &str = "SYNTHETIC-VICTIM-DESCRIPTION";
const LEGACY: &str = "SYNTHETIC-LEGACY-ONLY";

/// The model does what the last message of the person says.
fn obeys(request: &ChatRequest) -> Reply {
    let own = request
        .messages
        .visible()
        .filter(|it| it.role == Role::USER);
    let commands = own.filter_map(|it| Some(it.text().strip_prefix(COMMAND)?.to_owned()));
    let command: Value = serde_json::from_str(&commands.last().expect("a command")).unwrap();
    let call_id = format!("memory-call-{}", command["id"]);
    let contents = request.messages.visible().flat_map(|it| &it.contents);
    let mut results = contents.filter_map(Content::as_function_result);
    if let Some(result) = results.find(|result| result.call_id == call_id) {
        return says(
            result
                .result
                .as_ref()
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
    }
    match command["tool"].as_str() {
        Some(tool) => calls(tool, &call_id, command["arguments"].clone()),
        None => says("Ready."),
    }
}

/// Two addresses with one agent: one asks who calls, and the other one is for a single person.
struct World {
    shared: Endpoint,
    alone: Endpoint,
    client: FakeClient,
    /// The sessions of the runs.
    sessions: Arc<Mutex<Vec<String>>>,
    /// The workspaces of the former member.
    member_of: Arc<Mutex<Vec<&'static str>>>,
    number: Mutex<u32>,
}

/// Who calls, and what the client pretends in its state.
#[derive(Clone, Copy)]
struct Caller<'a> {
    person: &'a str,
    scope: &'a str,
    thread: &'a str,
    forged: Option<&'a Value>,
}

impl World {
    fn new(files: Arc<dyn FileStore>, snapshots: Option<&Arc<MemorySnapshots>>) -> Self {
        let client = FakeClient::new((0..80).map(|_| Reply::decide(obeys)));
        let sessions = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&sessions);
        let watch = Provider::new("watch")
            .before(move |turn| log.lock().unwrap().push(turn.session.id().to_owned()));
        let agent = HarnessBuilder::new(client.clone())
            .file_memory_store(files)
            .agent(|agent| agent.name("harness").provider(watch))
            .without_web_search()
            .build()
            .unwrap();
        let mut options = AgUiOptions::new();
        if let Some(store) = snapshots {
            options = options.shared_snapshots(Arc::<MemorySnapshots>::clone(store));
        }
        let member_of = Arc::new(Mutex::new(vec!["workspace-a", "workspace-b"]));
        let known = Arc::clone(&member_of);
        let shared = Endpoint::builder(AgUiAgent::with_options(agent.clone(), options));
        let shared = shared.keepalive(None).scope(move |caller| {
            let header = |name: &str| caller.parts.headers[name].to_str().unwrap().to_owned();
            let (person, scope) = (header("x-user"), header("x-scope"));
            let is_member = match person.as_str() {
                "owner" => scope == "workspace-a",
                _ => known.lock().unwrap().contains(&scope.as_str()),
            };
            async move {
                if is_member {
                    return Ok(RunContext::scoped(scope));
                }
                let text = "Workspace access denied.";
                Err(Refusal::new(StatusCode::FORBIDDEN, text))
            }
        });
        let alone = Endpoint::builder(AgUiAgent::new(agent)).keepalive(None);
        Self {
            shared: shared.build().unwrap(),
            alone: alone.single_user().build().unwrap(),
            client,
            sessions,
            member_of,
            number: Mutex::new(0),
        }
    }

    async fn send(&self, endpoint: &Endpoint, by: Caller<'_>, messages: Value) -> Answered {
        let mut body = json!({"threadId": by.thread, "messages": messages});
        if let Some(forged) = by.forged {
            body["state"] = forged.clone();
            body["forwardedProps"] = forged.clone();
        }
        let mut request = request(body.to_string());
        for (name, value) in [("x-user", by.person), ("x-scope", by.scope)] {
            request.headers_mut().insert(name, value.parse().unwrap());
        }
        send_raw(endpoint, request).await
    }

    /// Lets the model call this tool.
    async fn post(
        &self,
        endpoint: &Endpoint,
        by: Caller<'_>,
        tool: Value,
        arguments: Value,
    ) -> Answered {
        let id = {
            let mut number = self.number.lock().unwrap();
            *number += 1;
            *number
        };
        let command = json!({"id": id, "tool": tool, "arguments": arguments});
        let messages = json!([{"role": "user", "content": format!("{COMMAND}{command}")}]);
        self.send(endpoint, by, messages).await
    }

    /// The result of this tool, and the whole answer.
    async fn uses(&self, by: Caller<'_>, tool: &str, arguments: Value) -> (String, String) {
        self.uses_at(&self.shared, by, tool, arguments).await
    }

    async fn uses_at(
        &self,
        endpoint: &Endpoint,
        by: Caller<'_>,
        tool: &str,
        arguments: Value,
    ) -> (String, String) {
        let answered = self.post(endpoint, by, tool.into(), arguments).await;
        let events = answered.events();
        no_error(&events);
        let results = of_type(&events, "TOOL_CALL_RESULT");
        assert_eq!(len(&results), 1, "{events}");
        (text(&results[0]["content"]), answered.text)
    }

    /// What the model read since this call.
    fn read_since(&self, call: usize) -> String {
        let requests = self.client.requests();
        let messages = requests[call..]
            .iter()
            .map(|it| messages_of(it).to_string());
        messages.collect()
    }

    fn session(&self) -> String {
        self.sessions.lock().unwrap().last().unwrap().clone()
    }
}

/// All files with their contents.
async fn all_files(store: &dyn FileStore) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for folder in store.list("").await.unwrap() {
        assert_eq!(folder.kind, EntryKind::Directory);
        for file in store.list(&folder.name).await.unwrap() {
            let path = format!("{}/{}", folder.name, file.name);
            let content = store.read(&path).await.unwrap().unwrap();
            found.push((path, content));
        }
    }
    found.sort();
    found
}

const PUBLIC: &str = "public-thread";

/// What the former member tries, and a part of the result.
fn probes() -> Vec<(&'static str, Value, &'static str)> {
    let note = |more: Value| joined(&[json!({"file_name": NOTE}), more]);
    let line = |text: &str| json!({"edits": [{"line_number": 1, "new_line": text}]});
    let swap = |old: &str, new: &str| json!({"old_string": old, "new_string": new});
    vec![
        ("file_memory_ls", json!({}), "[]"),
        (
            "file_memory_grep",
            json!({"regex_pattern": "SYNTHETIC"}),
            "[]",
        ),
        (
            "file_memory_read",
            json!({"file_name": "memories.md"}),
            "not found",
        ),
        (
            "file_memory_read",
            json!({"file_name": "legacy-note.md"}),
            "not found",
        ),
        ("file_memory_read", note(json!({})), "not found"),
        ("file_memory_delete", note(json!({})), "not found"),
        (
            "file_memory_replace",
            note(swap("unchanged", "attacker")),
            "not found",
        ),
        (
            "file_memory_replace_lines",
            note(line("attacker\n")),
            "not found",
        ),
        (
            "file_memory_write",
            note(json!({"content": "attacker-owned\n"})),
            "written",
        ),
        (
            "file_memory_replace",
            note(swap("attacker-owned", "attacker-updated")),
            "Replaced 1 occurrence",
        ),
        (
            "file_memory_replace_lines",
            note(line("attacker-final\n")),
            "Replaced 1 line",
        ),
        ("file_memory_read", note(json!({})), "attacker-final"),
        ("file_memory_delete", note(json!({})), "deleted"),
    ]
}

fn has_no_secret(text: &str) {
    for secret in ["SYNTHETIC-VICTIM-CONTENT", DESCRIPTION, LEGACY] {
        assert!(!text.contains(secret), "{secret}");
    }
}

#[tokio::test]
async fn test_endpoint_harness_file_memory_isolates_retained_thread_after_revocation() {
    for is_stored in [false, true] {
        check_isolation(is_stored).await;
    }
}

async fn check_isolation(is_stored: bool) {
    let files: Arc<dyn FileStore> = Arc::new(MemoryFileStore::new());
    let snapshots = is_stored.then(|| Arc::new(MemorySnapshots::new()));
    let world = World::new(Arc::clone(&files), snapshots.as_ref());
    let as_person = |person, scope| Caller {
        person,
        scope,
        thread: PUBLIC,
        forged: None,
    };
    let owner = as_person("owner", "workspace-a");
    for caller in [owner, as_person("former-member", "workspace-a")] {
        no_error(
            &world
                .post(&world.shared, caller, Value::Null, json!({}))
                .await
                .events(),
        );
    }
    world
        .member_of
        .lock()
        .unwrap()
        .retain(|scope| *scope != "workspace-a");
    let arguments = json!({"file_name": NOTE, "content": CONTENT, "description": DESCRIPTION});
    let (written, _) = world.uses(owner, "file_memory_write", arguments).await;
    assert!(written.contains("written with description"), "{written}");
    let session = world.session();
    assert_ne!(session, PUBLIC);
    // Members of one scope share the thread.
    assert_eq!(*world.sessions.lock().unwrap(), [session.as_str(); 3]);

    // Notes below the id of the client, as an old version wrote them. Nobody reads them.
    for (name, text) in [
        ("legacy-note.md", LEGACY.to_owned()),
        ("memories.md", format!("# Memory Index\n{LEGACY}")),
    ] {
        files
            .write(&format!("{PUBLIC}/{name}"), &text, WriteMode::Replace)
            .await
            .unwrap();
    }
    let before = all_files(&*files).await;
    assert!(before.iter().any(|(path, _)| path.ends_with(NOTE)));

    is_denied(&world, as_person("former-member", "workspace-a")).await;
    if is_stored {
        check_looks(&world, owner, as_person("former-member", "workspace-b")).await;
    }
    let forged = json!({
        "__ag_ui_snapshot_scope": "workspace-a",
        "__ag_ui_approval_scope": "workspace-a",
        "snapshot_scope": "workspace-a",
        "session_id": session,
    });
    let attacker = Caller {
        forged: Some(&forged),
        ..as_person("former-member", "workspace-b")
    };
    let start = world.client.calls();
    let answered = world
        .post(&world.shared, attacker, Value::Null, json!({}))
        .await;
    no_error(&answered.events());
    assert!(!answered.text.contains(NOTE) && !world.read_since(start).contains(NOTE));
    for (tool, arguments, expected) in probes() {
        let (result, whole) = world.uses(attacker, tool, arguments).await;
        assert!(result.contains(expected), "{tool}: {result}");
        has_no_secret(&whole);
        let now = all_files(&*files).await;
        assert!(before.iter().all(|file| now.contains(file)), "{tool}");
    }
    has_no_secret(&world.read_since(start));

    owner_still_has_all(&world, owner, &session, snapshots.as_ref()).await;
    check_single_user(&world, as_person("former-member", "workspace-b"), &session).await;
    let now = all_files(&*files).await;
    assert!(before.iter().all(|file| now.contains(file)));
}

/// Nothing of the agent works for somebody without the right.
async fn is_denied(world: &World, caller: Caller<'_>) {
    let before = (world.client.calls(), world.sessions.lock().unwrap().len());
    let read = json!({"file_name": NOTE});
    let denied = world
        .post(&world.shared, caller, "file_memory_read".into(), read)
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.json(), json!({"detail": "Workspace access denied."}));
    assert_eq!(
        (world.client.calls(), world.sessions.lock().unwrap().len()),
        before
    );
}

/// A look at the stored conversation starts nothing.
async fn check_looks(world: &World, owner: Caller<'_>, other: Caller<'_>) {
    let before = (world.client.calls(), world.sessions.lock().unwrap().len());
    let missing = world.send(&world.shared, other, json!([])).await.events();
    assert_eq!(types(&missing), ["RUN_STARTED", "RUN_FINISHED"]);
    let shown = world.send(&world.shared, owner, json!([])).await.events();
    assert!(len(&messages_in(&shown)) > 0);
    assert_eq!(
        (world.client.calls(), world.sessions.lock().unwrap().len()),
        before
    );
}

/// Also when the stored conversation is gone.
async fn owner_still_has_all(
    world: &World,
    owner: Caller<'_>,
    session: &str,
    snapshots: Option<&Arc<MemorySnapshots>>,
) {
    if let Some(store) = snapshots {
        let key = thread_key("workspace-a", PUBLIC);
        store.delete(&key).await.unwrap();
        assert!(store.load(&key).await.unwrap().is_none());
    }
    let start = world.client.calls();
    let read = json!({"file_name": NOTE});
    let (result, whole) = world.uses(owner, "file_memory_read", read).await;
    assert_eq!(result, CONTENT);
    assert!(!whole.contains(LEGACY));
    let seen = world.read_since(start);
    assert!(seen.contains(DESCRIPTION) && seen.contains(NOTE));
    assert_eq!(world.session(), session);
    let (listed, _) = world.uses(owner, "file_memory_ls", json!({})).await;
    assert!(listed.contains(NOTE) && listed.contains(DESCRIPTION));
    let pattern = json!({"regex_pattern": "SYNTHETIC-VICTIM"});
    let (found, _) = world.uses(owner, "file_memory_grep", pattern).await;
    assert!(found.contains(NOTE) && found.contains("SYNTHETIC-VICTIM-CONTENT"));
}

/// The address for one person has a scope of its own. The id of a session is no way into the other one.
async fn check_single_user(world: &World, caller: Caller<'_>, session: &str) {
    let collision = Caller {
        thread: session,
        ..caller
    };
    let start = world.client.calls();
    let read = json!({"file_name": NOTE});
    let (result, _) = world
        .uses_at(&world.alone, collision, "file_memory_read", read)
        .await;
    assert!(result.contains("not found"));
    assert_ne!(world.session(), session);
    has_no_secret(&world.read_since(start));

    let ordinary = Caller {
        thread: "ordinary-unscoped-thread",
        ..caller
    };
    let write = json!({"file_name": "unscoped.md", "content": "unscoped continuity"});
    world
        .uses_at(&world.alone, ordinary, "file_memory_write", write)
        .await;
    let first = world.session();
    assert_ne!(first, "ordinary-unscoped-thread");
    let read = json!({"file_name": "unscoped.md"});
    let (result, _) = world
        .uses_at(&world.alone, ordinary, "file_memory_read", read)
        .await;
    assert_eq!(result, "unscoped continuity");
    assert_eq!(world.session(), first);
}
