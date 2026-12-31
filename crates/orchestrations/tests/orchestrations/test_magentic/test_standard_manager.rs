//! The usual manager, called from an executor of a small workflow.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::Message;
use agent_framework_orchestrations::{
    MagenticContext, MagenticManager as _, MagenticProgressLedger, MagenticTaskLedger,
    StandardMagenticManager, TeamMember,
};
use agent_framework_testkit::ScriptedAgent;
use agent_framework_workflows::{BoxError, Context, Executor, WorkflowBuilder};
use serde_json::{Value, json};

use super::FakeManager;
use crate::common::done;

/// Runs this code in an executor.
async fn inside<T, R>(work: impl Fn(Context) -> R + Send + Sync + 'static) -> T
where
    T: Send + 'static,
    R: Future<Output = T> + Send + 'static,
{
    let place = Arc::new(Mutex::new(None));
    let result = Arc::clone(&place);
    let build = Executor::builder("inside").on(move |_: String, ctx: Context| {
        let (work, place) = (work(ctx), Arc::clone(&place));
        async move {
            let value = work.await;
            *place.lock().unwrap() = Some(value);
            Ok(())
        }
    });
    let workflow = WorkflowBuilder::new(build.build().unwrap()).build();
    done(workflow.unwrap().run("go".to_owned())).await;
    result.lock().unwrap().take().unwrap()
}

fn task() -> MagenticContext {
    let alice = TeamMember {
        name: "alice".to_owned(),
        description: "desc".to_owned(),
    };
    MagenticContext::new("task", [alice])
}

fn ledger(speaker: &str) -> String {
    let answer = |answer: Value| json!({"reason": "r", "answer": answer});
    let ledger = json!({
        "is_request_satisfied": answer(json!(false)),
        "is_in_loop": answer(json!(false)),
        "is_progress_being_made": answer(json!(true)),
        "next_speaker": answer(json!(speaker)),
        "instruction_or_question": answer(json!("do")),
    });
    ledger.to_string()
}

/// Looks at the progress with an agent that gives these answers.
async fn look(replies: Vec<String>, attempts: usize) -> (Arc<ScriptedAgent>, Looked) {
    let agent = ScriptedAgent::new("manager", move |run, _| replies[run - 1].clone());
    let manager = StandardMagenticManager::new(Arc::<ScriptedAgent>::clone(&agent));
    let manager = Arc::new(manager.progress_attempts(attempts));
    let looked = inside(move |ctx| {
        let manager = Arc::clone(&manager);
        async move { manager.create_progress_ledger(task(), &ctx).await }
    });
    (agent, looked.await)
}

type Looked = Result<MagenticProgressLedger, BoxError>;

#[tokio::test]
async fn test_standard_manager_plan_and_replan_combined_ledger() {
    let plans = inside(|ctx| async move {
        let manager = FakeManager::satisfied();
        let first = manager.plan(task(), &ctx).await.unwrap();
        (first, manager.replan(task(), &ctx).await.unwrap())
    });
    let (first, second) = plans.await;
    assert!(first.text().contains("Facts:") && first.text().contains("Plan:"));
    assert!(second.text().contains("A2") && second.text().contains("Do Z"));
}

#[tokio::test]
async fn test_standard_manager_plan_and_replan_via_complete_monkeypatch() {
    let agent = ScriptedAgent::new("manager", |run, _| {
        ["fact1", "- step A", "updated", "- new step"][run - 1]
    });
    let manager = Arc::new(StandardMagenticManager::new(agent));
    let plans = inside(move |ctx| {
        let manager = Arc::clone(&manager);
        async move {
            let first = manager.plan(task(), &ctx).await.unwrap();
            (first, manager.replan(task(), &ctx).await.unwrap())
        }
    });
    let (first, second) = plans.await;
    let first = first.text();
    for part in [
        "We are working to address the following user request:",
        "Here is the plan to follow as best as possible:",
        "fact1",
        "- step A",
    ] {
        assert!(first.contains(part), "{first}");
    }
    let second = second.text();
    assert!(second.contains("updated") && second.contains("new step"));
}

#[tokio::test]
async fn test_standard_manager_progress_ledger_success_and_error() {
    let (_, good) = look(vec![ledger("alice")], 3).await;
    assert_eq!(good.unwrap().next_speaker.answer, "alice");
    let (agent, bad) = look(vec!["not-json".to_owned(); 3], 3).await;
    let error = bad.unwrap_err().to_string();
    assert!(error.contains("Progress ledger parse failed after 3 attempt(s)"));
    assert_eq!(agent.runs(), 3);
}

#[tokio::test]
async fn test_standard_manager_progress_ledger_retries_unknown_next_speaker() {
    let (agent, ledger) = look(vec![ledger("Alice"), ledger("alice")], 2).await;
    assert_eq!(ledger.unwrap().next_speaker.answer, "alice");
    assert_eq!(agent.runs(), 2);
}

#[tokio::test]
async fn test_standard_manager_progress_ledger_returns_unknown_speaker_after_retries() {
    let (agent, ledger) = look(vec![ledger("Alice"); 3], 3).await;
    assert_eq!(ledger.unwrap().next_speaker.answer, "Alice");
    assert_eq!(agent.runs(), 3);
}

#[tokio::test]
async fn test_standard_manager_progress_ledger_reports_parse_failure_after_unknown_speaker() {
    let no_json = "not-json".to_owned();
    let (_, ledger) = look(vec![ledger("Alice"), no_json.clone(), no_json], 3).await;
    let error = ledger.unwrap_err().to_string();
    assert!(error.contains("No JSON object found"), "{error}");
}

#[tokio::test]
async fn test_standard_manager_propagates_session_to_agent() {
    let agent = ScriptedAgent::saying("manager", "ok");
    let manager = StandardMagenticManager::new(Arc::<ScriptedAgent>::clone(&agent));
    let manager = Arc::new(manager);
    let plan: Message = inside(move |ctx| {
        let manager = Arc::clone(&manager);
        async move { manager.plan(task(), &ctx).await.unwrap() }
    })
    .await;
    assert!(plan.text().contains("ok"));
    let requests = agent.requests();
    let sessions = requests
        .iter()
        .map(|one| one.session.as_ref().unwrap().id());
    let sessions: Vec<_> = sessions.collect();
    assert_eq!(sessions.len(), 2);
    assert_ne!(sessions[0], sessions[1]);
}

#[test]
fn test_standard_manager_checkpoint_preserves_task_ledger() {
    let agent = ScriptedAgent::saying("manager", "ok");
    let ledger = MagenticTaskLedger {
        facts: "Custom facts".to_owned(),
        plan: "Custom plan".to_owned(),
    };
    let first = StandardMagenticManager::new(Arc::<ScriptedAgent>::clone(&agent));
    let state = first.with_task_ledger(ledger.clone()).save().unwrap();
    let second = StandardMagenticManager::new(agent);
    assert_eq!(second.task_ledger(), None);
    second.restore(state).unwrap();
    assert_eq!(second.task_ledger(), Some(ledger));
}

#[test]
fn test_standard_manager_checkpoint_restore_empty_state() {
    let manager = StandardMagenticManager::new(ScriptedAgent::saying("manager", "ok"));
    manager.restore(Value::Null).unwrap();
    assert_eq!(manager.task_ledger(), None);
}
