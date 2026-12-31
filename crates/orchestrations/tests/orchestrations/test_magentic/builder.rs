//! The settings.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::telemetry::{feature_token, features};
use agent_framework_core::{Agent, Environment, Settings};
use agent_framework_orchestrations::{
    MagenticBuilder, MagenticPlanReviewRequest, MagenticPlanReviewResponse, MagenticProgressLedger,
    MagenticPrompts, MagenticTaskLedger, StandardMagenticManager,
};
use agent_framework_testkit::{FakeClient, ScriptedAgent, say};

use super::plan_review::review;
use super::{FakeManager, dummy, team};
use crate::common::{done, outputs, pairs, streamed};

fn reply() -> MagenticBuilder {
    MagenticBuilder::new([ScriptedAgent::saying("agentA", "reply from agentA")])
}

fn ok() -> Arc<dyn Agent> {
    ScriptedAgent::saying("manager", "ok")
}

#[test]
fn test_magentic_builder_marks_feature_with_custom_manager() {
    team(&FakeManager::satisfied()).build().unwrap();
    let settings = Settings::new("").with_environment(Environment::empty());
    let token = feature_token(&settings).unwrap();
    let mask = u128::from_str_radix(token.split_once('.').unwrap().1, 16).unwrap();
    assert_ne!(mask & (1 << features::ORCHESTRATION_MAGENTIC), 0);
}

#[test]
fn test_magentic_builder_uses_stable_default_and_custom_name() {
    let builder = team(&FakeManager::satisfied());
    assert_eq!(builder.build().unwrap().name(), "Magentic");
    let own = builder.name("custom-magentic").build().unwrap();
    assert_eq!(own.name(), "custom-magentic");
}

#[test]
fn test_magentic_builder_rejects_multiple_manager_configurations() {
    let builder = reply().manager(FakeManager::satisfied).manager_agent(ok());
    let error = builder.build().unwrap_err();
    assert!(error.message().contains("Exactly one of"), "{error}");
}

#[test]
fn test_magentic_builder_requires_exactly_one_manager_option() {
    let error = reply().build().unwrap_err();
    assert!(error.message().contains("No manager configured"), "{error}");
    let builder = reply().manager(FakeManager::satisfied);
    let error = builder.manager(FakeManager::once).build().unwrap_err();
    assert!(error.message().contains("Exactly one of"), "{error}");
}

#[tokio::test]
async fn test_magentic_with_manager_factory() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let builder = reply().manager(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        FakeManager::satisfied()
    });
    let workflow = builder.build().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let events = streamed(workflow.run("test task".to_owned())).await;
    assert_eq!(outputs(&events).len(), 1);
}

/// The manager says only "ok", which is no JSON. So the team begins again until the run fails.
#[tokio::test]
async fn test_magentic_with_agent_factory() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let builder = reply().manager(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        StandardMagenticManager::new(ok()).progress_attempts(1)
    });
    let workflow = builder.max_rounds(1).build().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let events = streamed(workflow.run("test task".to_owned())).await;
    let limit = "Workflow terminated due to reaching maximum round count.";
    assert_eq!(outputs(&events), pairs(&[("magentic_orchestrator", limit)]));
}

/// Three rounds without progress are fine, and the fourth one is too much.
#[tokio::test]
async fn test_magentic_manager_agent_uses_default_max_stall_count() {
    let manager = FakeManager::new(|look, _| match look {
        5 => MagenticProgressLedger::satisfied(),
        _ => MagenticProgressLedger::speak("agentA", "go on").without_progress(),
    });
    let own = manager.clone();
    let workflow = reply().manager(move || own.clone()).build().unwrap();
    done(workflow.run("task".to_owned())).await;
    let seen = manager.seen.lock().unwrap();
    let stalls: Vec<_> = seen.looks.iter().map(|look| look.stall_count).collect();
    assert_eq!(stalls, [0, 1, 2, 3, 0]);
    assert_eq!(seen.replans, 1);
}

/// Each workflow has a new manager without facts, and the same agent.
#[tokio::test]
async fn test_magentic_manager_agent_reusable_builder() {
    let agent = ScriptedAgent::saying("manager", "ok");
    let builder = MagenticBuilder::new([dummy("agentA")]).plan_review(true);
    let builder = builder.manager_agent(Arc::<ScriptedAgent>::clone(&agent));
    for _ in 0..2 {
        let workflow = builder.build().unwrap();
        streamed(workflow.run("task".to_owned())).await;
    }
    let inputs = agent.inputs();
    assert_eq!(inputs.len(), 4);
    assert_eq!(inputs[..2], inputs[2..]);
}

fn short_prompts() -> MagenticPrompts {
    MagenticPrompts {
        task_ledger_facts: "FACTS:{task}".to_owned(),
        task_ledger_plan: "PLAN".to_owned(),
        task_ledger_facts_update: "UPDATE:{task}:{old_facts}".to_owned(),
        task_ledger_plan_update: "REVISED PLAN".to_owned(),
        ..MagenticPrompts::default()
    }
}

#[tokio::test]
async fn test_magentic_reusable_builder_keeps_interleaved_task_ledgers_separate() {
    // The agent repeats the last message.
    let agent = ScriptedAgent::new("manager", |_, request| request.input.last().unwrap().text());
    let shared: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(&agent);
    let builder = reply().plan_review(true).manager(move || {
        StandardMagenticManager::new(Arc::clone(&shared)).prompts(short_prompts())
    });
    let mut open = Vec::new();
    for task in ["A_ONLY", "B_ONLY"] {
        let workflow = builder.build().unwrap();
        let events = streamed(workflow.run(task.to_owned())).await;
        open.push((task, workflow, review(&events)));
    }
    assert_eq!(agent.runs(), 4);
    for (task, workflow, (request, _)) in open {
        let before = agent.runs();
        let answer = MagenticPlanReviewResponse::revise(["Revise the plan"]);
        let events = streamed(workflow.resume().answer(&*request.request_id, answer)).await;
        let calls = agent.inputs().split_off(before);
        assert_eq!(calls.len(), 2);
        let update = format!("UPDATE:{task}:FACTS:{task}");
        assert_eq!(calls[0].last(), Some(&update));
        let other = if task == "A_ONLY" { "B_ONLY" } else { "A_ONLY" };
        assert!(calls.iter().flatten().all(|text| !text.contains(other)));
        let plan: MagenticPlanReviewRequest = review(&events).1;
        let plan = plan.plan.text();
        assert!(plan.contains(&update) && !plan.contains(other), "{plan}");
    }
}

#[test]
fn test_magentic_manager_factory_reusable_builder() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let builder = reply().manager(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        FakeManager::satisfied()
    });
    for expected in 1..=2 {
        builder.build().unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), expected);
    }
}

/// Each setting shows in what the agent gets.
#[tokio::test]
async fn test_magentic_manager_agent_with_standard_manager_options() {
    let agent = ScriptedAgent::new("manager", |run, _| match run {
        1 => "facts",
        2 => "plan",
        3 => {
            r#"{"is_request_satisfied": {"answer": false}, "is_in_loop": {"answer": true},
                "is_progress_being_made": {"answer": false}, "next_speaker": {"answer": "agentA"},
                "instruction_or_question": {"answer": "go"}}"#
        }
        4 => "better facts",
        5 => "better plan",
        6 => {
            r#"{"is_request_satisfied": {"answer": true}, "is_in_loop": {"answer": false},
                "is_progress_being_made": {"answer": true}}"#
        }
        _ => "final",
    });
    let prompts = MagenticPrompts {
        task_ledger_facts: "Custom facts prompt: {task}".to_owned(),
        task_ledger_plan: "Custom plan prompt: {team}".to_owned(),
        task_ledger_full: "Custom full prompt: {task} {team} {facts} {plan}".to_owned(),
        task_ledger_facts_update: "Custom facts update: {task} {old_facts}".to_owned(),
        task_ledger_plan_update: "Custom plan update: {team}".to_owned(),
        progress_ledger: "Custom progress: {task} {team} {names}".to_owned(),
        final_answer: "Custom final: {task}".to_owned(),
    };
    let shared: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(&agent);
    let helper = ScriptedAgent::described("agentA", Some("helps"), |_, _| "reply");
    let builder = MagenticBuilder::new([helper])
        .manager(move || {
            StandardMagenticManager::new(Arc::clone(&shared))
                .prompts(prompts.clone())
                .with_task_ledger(MagenticTaskLedger {
                    facts: "Custom facts".to_owned(),
                    plan: "Custom plan".to_owned(),
                })
        })
        .max_stalls(0)
        .max_resets(2)
        .max_rounds(10);
    let events = streamed(builder.build().unwrap().run("T".to_owned())).await;
    assert_eq!(
        outputs(&events),
        pairs(&[("magentic_orchestrator", "final")])
    );
    let inputs = agent.inputs();
    let last: Vec<_> = inputs
        .iter()
        .map(|texts| &*texts[texts.len() - 1])
        .collect();
    let progress = "Custom progress: T - agentA: helps agentA";
    let expected = [
        "Custom facts prompt: T",
        "Custom plan prompt: - agentA: helps",
        progress,
        "Custom facts update: T facts",
        "Custom plan update: - agentA: helps",
        progress,
        "Custom final: T",
    ];
    assert_eq!(last, expected);
    assert_eq!(
        inputs[2][1],
        "Custom full prompt: T - agentA: helps facts plan"
    );
}

/// The options of the agent stay its own.
#[tokio::test]
async fn test_standard_manager_does_not_duplicate_history() {
    let client = FakeClient::new([say("recorded"), say("recorded")]);
    let agent = ChatAgent::builder(client.clone()).name("MagenticManager");
    let agent: Arc<dyn Agent> = Arc::new(agent.build().unwrap());
    let workflow = reply().manager_agent(agent).plan_review(true).build();
    streamed(workflow.unwrap().run("Is the system healthy?".to_owned())).await;
    let requests = client.requests();
    assert_eq!(requests.len(), 2);
    let count = |call: usize, marker: &str| {
        let messages = requests[call].messages.visible();
        messages.filter(|one| one.text().contains(marker)).count()
    };
    let facts = "Below I will present you a request.";
    assert_eq!((count(0, facts), count(1, facts)), (1, 1));
    assert_eq!(count(1, "Fantastic. To address this request"), 1);
}
