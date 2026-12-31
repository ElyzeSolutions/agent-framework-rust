//! Modes: the state, the instructions, the tools and the notices.

use agent_framework_core::types::Role;
use agent_framework_core::{ContextProvider, Session};
use agent_framework_harness::ModeProvider;
use agent_framework_harness::mode::{Modes, Notice};
use serde_json::{Value, json};

use crate::support::{call, call_json, instructions, messages, names, turn};

const PLAN: &str = "You are currently operating in the plan mode.";
const EXECUTE: &str = "You are currently operating in the execute mode.";
const WAITING: &str = "previous_mode_for_notification";

fn session() -> Session {
    Session::with_id("session-1")
}

fn state(session: &Session, key: &str) -> Value {
    session.get(key).unwrap().unwrap()
}

fn get(session: &Session) -> String {
    Modes::default().current(session).unwrap()
}

fn set(session: &Session, mode: &str) -> String {
    Modes::default()
        .change(session, mode, Notice::NextRun)
        .unwrap()
}

#[test]
fn test_get_and_set_agent_mode_manage_session_state() {
    let session = session();
    assert_eq!(get(&session), "plan");
    let expected = json!({"current_mode": "plan"});
    assert_eq!(state(&session, "agent_mode"), expected);
    assert_eq!(set(&session, " execute "), "execute");
    assert_eq!(get(&session), "execute");

    let custom = Modes::new(["draft", "final"]).unwrap();
    let custom = custom.with_default("draft").unwrap();
    assert_eq!(custom.current(&Session::new()).unwrap(), "draft");

    let error = Modes::default().change(&session, "ship", Notice::NextRun);
    let error = error.unwrap_err();
    let expected = "Invalid mode: ship. Supported modes are 'plan', 'execute'.";
    assert_eq!(error.message(), expected);
}

/// Python checks the names at each use, so it can touch a session. Here a set without a mode never comes to a session.
#[test]
fn test_get_agent_mode_rejects_empty_available_modes() {
    let error = Modes::new::<&str>([]).unwrap_err();
    let expected = "available_modes must contain at least one mode.";
    assert_eq!(error.message(), expected);
}

#[test]
fn test_set_agent_mode_rejects_empty_available_modes() {
    let session = session();
    let result =
        Modes::new::<&str>([]).and_then(|modes| modes.change(&session, "plan", Notice::NextRun));
    let error = result.unwrap_err();
    assert!(error.message().contains("at least one mode"));
    assert!(!session.contains("agent_mode"));
}

#[test]
fn test_agent_mode_helpers_reject_non_dict_provider_state() {
    let session = session();
    session.set("agent_mode", json!("unrelated state"));
    let modes = Modes::default();
    let read = modes.current(&session).unwrap_err();
    let written = modes.change(&session, "execute", Notice::NextRun);
    for error in [read, written.unwrap_err()] {
        let expected = "Session state for source_id 'agent_mode' must be a dict, got str.";
        assert_eq!(error.message(), expected);
    }
    assert_eq!(state(&session, "agent_mode"), "unrelated state");
}

#[test]
fn test_agent_mode_context_provider_validates_configuration() {
    let nothing: [(&str, &str); 0] = [];
    let error = ModeProvider::with_modes(nothing).unwrap_err();
    assert!(error.message().contains("at least one mode"));
    let error = ModeProvider::new().with_default("ship").unwrap_err();
    assert!(error.message().contains("Invalid mode"));
}

#[tokio::test]
async fn test_external_read_with_provider_config_preserves_nondefault_mode() {
    let provider = ModeProvider::new().with_default("execute").unwrap();
    // A read with other settings stores its own default, and that is the mode of the session then.
    let poisoned = session();
    assert_eq!(get(&poisoned), "plan");
    let run = turn(&provider, &poisoned).await;
    assert!(instructions(&run).contains(PLAN));

    let session = session();
    assert_eq!(provider.modes().current(&session).unwrap(), "execute");
    let run = turn(&provider, &session).await;
    assert!(instructions(&run).contains(EXECUTE));
}

#[tokio::test]
async fn test_agent_mode_context_provider_normalizes_custom_modes() {
    let session = session();
    let modes = [("Draft", "Draft it."), ("Final", "Finalize it.")];
    let provider = ModeProvider::with_modes(modes).unwrap();
    let provider = provider.with_default("Draft").unwrap();
    let text = instructions(&turn(&provider, &session).await);
    for part in [
        "#### Draft\n\nDraft it.",
        "#### Final\n\nFinalize it.",
        "You are currently operating in the draft mode.",
    ] {
        assert!(text.contains(part), "{part}");
    }
    let modes = provider.modes();
    assert_eq!(modes.current(&session).unwrap(), "draft");
    let changed = modes.change(&session, "draft", Notice::NextRun);
    assert_eq!(changed.unwrap(), "draft");
    assert_eq!(modes.current(&session).unwrap(), "draft");
}

#[tokio::test]
async fn test_agent_mode_context_provider_serializes_tool_outputs_as_json() {
    let name = "edit \"preview\"";
    let provider = ModeProvider::with_modes([(name, "Preview edits.")]).unwrap();
    let run = turn(&provider, &session()).await;
    let read = call_json(&run, "mode_get", json!({})).await;
    assert_eq!(read, json!({"mode": name}));
    let changed = call_json(&run, "mode_set", json!({"mode": name})).await;
    let message = format!("Mode changed to '{name}'.");
    assert_eq!(changed, json!({"mode": name, "message": message}));
}

#[tokio::test]
async fn test_agent_mode_context_provider_updates_agent_mode() {
    let session = session();
    let provider = ModeProvider::new();
    let run = turn(&provider, &session).await;
    let text = instructions(&run);
    for part in [
        "## Agent Mode",
        "Use the mode_set tool to switch between modes as your work progresses.",
        "ask clarifying questions, discuss options, and get user approval before proceeding",
        "If you encounter ambiguity",
        PLAN,
    ] {
        assert!(text.contains(part), "{part}");
    }
    let read = call_json(&run, "mode_get", json!({})).await;
    assert_eq!(read, json!({"mode": "plan"}));
    let changed = call_json(&run, "mode_set", json!({"mode": "execute"})).await;
    let expected = json!({"mode": "execute", "message": "Mode changed to 'execute'."});
    assert_eq!(changed, expected);
    assert_eq!(get(&session), "execute");
    assert_eq!(set(&session, "plan"), "plan");
}

#[tokio::test]
async fn test_agent_mode_provider_tool_exposure() {
    for (has_set, has_get) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut provider = ModeProvider::new();
        if !has_set {
            provider = provider.without_mode_set();
        }
        if !has_get {
            provider = provider.without_mode_get();
        }
        let session = session();
        let run = turn(&provider, &session).await;
        let exposed = [("mode_set", has_set), ("mode_get", has_get)];
        let expected = exposed.iter().filter(|(_, is_there)| *is_there);
        let expected: Vec<_> = expected.map(|(name, _)| *name).collect();
        assert_eq!(names(&run), expected);
        assert!(run.tools.iter().all(|tool| !tool.spec().needs_approval));

        let text = instructions(&run);
        assert_eq!(text.contains("mode_set"), has_set);
        assert_eq!(text.contains("mode_get"), has_get);
        assert!(text.contains("### Mandatory Mode based Workflow"));
        assert!(text.contains("get user approval before proceeding"));
        assert!(text.contains(PLAN));
        assert_eq!(get(&session), "plan");
        let hidden = "only after the mode has changed";
        assert_eq!(text.contains(hidden), !has_set);
        if has_set {
            call(&run, "mode_set", json!({"mode": "execute"})).await;
        }
        if has_get {
            let mode = if has_set { "execute" } else { "plan" };
            let read = call_json(&run, "mode_get", json!({})).await;
            assert_eq!(read, json!({"mode": mode}));
        }
    }
}

/// `reference.json` has the texts of the Python version, see `tests/own`. Here the two ways to leave the instructions out are equal.
#[test]
fn test_agent_mode_provider_preserves_default_instructions() {
    let _hidden = ModeProvider::new().without_mode_set().without_mode_get();
    let usual = ModeProvider::new().instructions("plan");
    let empty = ModeProvider::new().with_instructions("");
    assert_eq!(empty.instructions("plan"), usual);
    let reference = include_str!("../own/reference.json");
    let reference: Value = serde_json::from_str(reference).unwrap();
    assert_eq!(usual, reference["mode"]["instructions"][0]);
}

#[test]
fn test_agent_mode_provider_preserves_custom_instructions() {
    let text = "Custom mode_get and mode_set guidance for {current_mode}.";
    let own = "Use update_mode, not mode_set or mode_get. {current_mode}\n{available_modes}";
    for (has_own_text, has_own_modes) in
        [(true, true), (true, false), (false, true), (false, false)]
    {
        let (mut provider, mode) = if has_own_modes {
            (
                ModeProvider::with_modes([("draft", text)]).unwrap(),
                "draft",
            )
        } else {
            (ModeProvider::new(), "plan")
        };
        provider = provider.without_mode_set().without_mode_get();
        if has_own_text {
            provider = provider.with_instructions(own);
        }
        let written = provider.instructions(mode);
        assert!(!written.contains("{available_modes}"));
        assert!(!written.contains("{current_mode}"));
        if has_own_modes {
            let guidance = format!("Custom mode_get and mode_set guidance for {mode}.");
            assert!(written.contains(&guidance));
        }
        if has_own_text {
            let start = format!("Use update_mode, not mode_set or mode_get. {mode}\n");
            assert!(written.starts_with(&start));
        }
        if !has_own_modes && !has_own_text {
            assert!(!written.contains("mode_set"));
            assert!(!written.contains("mode_get"));
        }
    }
}

#[tokio::test]
async fn test_agent_mode_provider_hidden_tools_preserve_state_and_notifications() {
    let session = session();
    let hidden = ModeProvider::new().without_mode_set().without_mode_get();
    let provider = hidden.with_id("ui_mode").with_default("execute").unwrap();
    let modes = provider.modes();
    let run = turn(&provider, &session).await;
    assert_eq!(run.tools.len(), 0);
    assert!(instructions(&run).contains(EXECUTE));
    assert_eq!(modes.current(&session).unwrap(), "execute");
    modes.change(&session, "plan", Notice::NextRun).unwrap();

    let run = turn(&provider, &session).await;
    assert!(instructions(&run).contains(PLAN));
    let [(id, notices)] = run.context() else {
        panic!("There is not one notice.");
    };
    assert_eq!(&**id, "ui_mode");
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].role, Role::USER);
    assert!(notices[0].text().contains("from \"execute\" to \"plan\""));
    assert_eq!(state(&session, "ui_mode"), json!({"current_mode": "plan"}));

    modes.change(&session, "plan", Notice::NextRun).unwrap();
    assert_eq!(turn(&provider, &session).await.context().len(), 0);

    let changed = ModeProvider::new().with_id("ui_mode");
    let changed = changed.with_default("execute").unwrap();
    let run = turn(&changed, &session).await;
    assert!(instructions(&run).contains(PLAN));
    assert_eq!(changed.modes().current(&session).unwrap(), "plan");
    assert!(!session.contains("agent_mode"));
}

#[test]
fn test_default_mode_falls_back_to_first_available_mode() {
    let modes = Modes::new(["draft", "final"]).unwrap();
    assert_eq!(modes.current(&session()).unwrap(), "draft");
    let modes = [("Draft", "Draft it."), ("Final", "Finalize it.")];
    let provider = ModeProvider::with_modes(modes).unwrap();
    assert_eq!(provider.modes().default_mode(), "draft");
}

#[test]
fn test_get_agent_mode_falls_back_when_stored_mode_not_in_available_modes() {
    let session = session();
    set(&session, "execute");
    assert_eq!(state(&session, "agent_mode")["current_mode"], "execute");
    let modes = Modes::new(["draft", "final"]).unwrap();
    assert_eq!(modes.current(&session).unwrap(), "draft");
    assert_eq!(state(&session, "agent_mode")["current_mode"], "draft");
}

#[test]
fn test_set_agent_mode_records_previous_mode_for_external_change_notification() {
    let session = session();
    set(&session, "plan");
    set(&session, "execute");
    let expected = json!({"current_mode": "execute", WAITING: "plan"});
    assert_eq!(state(&session, "agent_mode"), expected);
}

#[test]
fn test_set_agent_mode_no_op_does_not_record_previous_mode() {
    let session = session();
    set(&session, "plan");
    set(&session, "plan");
    assert_eq!(state(&session, "agent_mode").get(WAITING), None);
}

#[test]
fn test_set_agent_mode_can_skip_external_change_notification() {
    let session = session();
    set(&session, "plan");
    let modes = Modes::default();
    modes.change(&session, "execute", Notice::None).unwrap();
    assert_eq!(get(&session), "execute");
    assert_eq!(state(&session, "agent_mode").get(WAITING), None);
}

#[test]
fn test_set_agent_mode_without_notification_clears_pending_notification() {
    let session = session();
    set(&session, "plan");
    set(&session, "execute");
    assert_eq!(state(&session, "agent_mode")[WAITING], "plan");
    let modes = Modes::default();
    modes.change(&session, "plan", Notice::None).unwrap();
    assert_eq!(get(&session), "plan");
    assert_eq!(state(&session, "agent_mode").get(WAITING), None);
}

#[tokio::test]
async fn test_agent_mode_provider_injects_user_message_after_external_change() {
    let session = session();
    let provider = ModeProvider::new();
    let run = turn(&provider, &session).await;
    call(&run, "mode_set", json!({"mode": "execute"})).await;
    let id = provider.id();
    assert_eq!(state(&session, id).get(WAITING), None);

    let modes = provider.modes();
    modes.change(&session, "plan", Notice::NextRun).unwrap();
    assert_eq!(state(&session, id)[WAITING], "execute");
    let run = turn(&provider, &session).await;
    assert!(instructions(&run).contains(PLAN));
    let notices = messages(&run);
    assert_eq!(notices.len(), 1);
    for part in ["Mode changed", "\"execute\"", "\"plan\""] {
        assert!(notices[0].contains(part), "{part}");
    }
    assert_eq!(state(&session, id).get(WAITING), None);
    assert_eq!(messages(&turn(&provider, &session).await).len(), 0);
}
