//! `PromptTemplatesTests.cs`: what the agent of the manager gets.

use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_orchestrations::{MagenticBuilder, MagenticPrompts, StandardMagenticManager};
use agent_framework_testkit::ScriptedAgent;

use crate::common::{echo, streamed};
use crate::magentic::{ledger, replay, satisfied};

const TASK: &str = "UNIQUE_TASK_TEXT";
const TEAM: &str = "- Researcher: <no description, use name to identify the purpose of this participant>\n\
    - Coder: <no description, use name to identify the purpose of this participant>";

/// The prompts of one run with a reset. The full prompt is the plan that the manager sees in the history.
struct Rendered {
    facts: String,
    plan: String,
    full: String,
    progress: String,
    facts_update: String,
    plan_update: String,
    final_answer: String,
}

impl Rendered {
    /// The ones that ask for normal text.
    fn prose(&self) -> [&str; 5] {
        [
            &self.facts,
            &self.facts_update,
            &self.plan,
            &self.plan_update,
            &self.final_answer,
        ]
    }
}

async fn render(task: &str, prompts: MagenticPrompts, language: &str) -> Rendered {
    let stalled = ledger(false, true, false, "Coder", "x");
    let manager = replay([
        "UNIQUE_FACTS_TEXT",
        "UNIQUE_PLAN_TEXT",
        &stalled,
        "new facts",
        "new plan",
        &satisfied(),
        "end",
    ]);
    let agent: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(&manager);
    let language = language.to_owned();
    let builder = MagenticBuilder::new([echo("Researcher"), echo("Coder")]).manager(move || {
        let manager = StandardMagenticManager::new(Arc::clone(&agent));
        manager
            .prompts(prompts.clone())
            .response_language(&language)
    });
    let workflow = builder.max_stalls(0).build().unwrap();
    streamed(workflow.run(task.to_owned())).await;
    let inputs = manager.inputs();
    let last = |call: usize| inputs[call].last().unwrap().clone();
    Rendered {
        facts: last(0),
        plan: last(1),
        full: inputs[2][1].clone(),
        progress: last(2),
        facts_update: last(3),
        plan_update: last(4),
        final_answer: last(6),
    }
}

async fn usual(language: &str) -> Rendered {
    render(TASK, MagenticPrompts::default(), language).await
}

fn check(prompt: &str, parts: &[&str]) {
    for part in parts {
        assert!(prompt.contains(part), "{part} is not in {prompt}");
    }
}

#[tokio::test]
async fn prose_prompt_default_is_english_without_language_directive() {
    for prompt in usual("  ").await.prose() {
        assert!(!prompt.contains("Write your entire response in"));
        assert!(!prompt.contains("Do not use any other language"));
    }
}

#[tokio::test]
async fn facts_prompt_default_uses_original_english_headings_and_substitutes_task() {
    let prompt = usual("").await.facts;
    check(
        &prompt,
        &[
            "Your answer should use headings:",
            "GIVEN OR VERIFIED FACTS",
            TASK,
        ],
    );
}

#[tokio::test]
async fn progress_ledger_prompt_default_has_schema_contract_without_language_directive() {
    let prompt = usual("").await.progress;
    let contract = [
        "DO NOT OUTPUT ANYTHING OTHER THAN JSON",
        "next_speaker",
        "instruction_or_question",
    ];
    check(&prompt, &contract);
    assert!(!prompt.contains("Do not translate the JSON keys"));
}

#[tokio::test]
async fn prose_prompt_with_response_language_pins_concrete_language() {
    for prompt in usual(" Esperanto ").await.prose() {
        check(
            prompt,
            &["Write your entire response in Esperanto, including"],
        );
    }
}

#[tokio::test]
async fn progress_ledger_prompt_with_response_language_pins_concrete_language_and_preserves_schema_contract()
 {
    let parts = [
        "in Esperanto",
        "Do not translate the JSON keys",
        "must not be translated",
        "DO NOT OUTPUT ANYTHING OTHER THAN JSON",
        "next_speaker",
        "instruction_or_question",
    ];
    check(&usual("Esperanto").await.progress, &parts);
}

#[tokio::test]
async fn full_task_ledger_prompt_never_appends_language_directive_and_substitutes_facts_and_plan() {
    let prompt = usual("Esperanto").await.full;
    assert!(!prompt.contains("Write your entire response in"));
    check(&prompt, &[TASK, "UNIQUE_FACTS_TEXT", "UNIQUE_PLAN_TEXT"]);
}

#[tokio::test]
async fn prompt_override_replaces_body_and_substitutes_placeholders() {
    let prompts = MagenticPrompts {
        task_ledger_facts: "CUSTOM facts request for {task}".to_owned(),
        ..MagenticPrompts::default()
    };
    let prompt = render(TASK, prompts, "").await.facts;
    assert_eq!(prompt, "CUSTOM facts request for UNIQUE_TASK_TEXT");
}

#[tokio::test]
async fn prompt_override_composes_with_response_language() {
    let prompts = MagenticPrompts {
        final_answer: "CUSTOM final answer for {task}".to_owned(),
        ..MagenticPrompts::default()
    };
    let prompt = render(TASK, prompts, "Esperanto").await.final_answer;
    check(
        &prompt,
        &["CUSTOM final answer for UNIQUE_TASK_TEXT", "in Esperanto"],
    );
}

#[tokio::test]
async fn facts_update_override_uses_available_ledger() {
    let prompts = MagenticPrompts {
        task_ledger_facts_update: "Update {task}. Old facts: [{old_facts}].".to_owned(),
        ..MagenticPrompts::default()
    };
    let prompt = render(TASK, prompts, "").await.facts_update;
    assert_eq!(
        prompt,
        "Update UNIQUE_TASK_TEXT. Old facts: [UNIQUE_FACTS_TEXT]."
    );
}

#[tokio::test]
async fn plan_overrides_render_initial_and_revised_plans() {
    let prompts = MagenticPrompts {
        task_ledger_plan: "Create a plan for {team}".to_owned(),
        task_ledger_plan_update: "Revise the plan for {team}".to_owned(),
        ..MagenticPrompts::default()
    };
    let rendered = render(TASK, prompts, "").await;
    assert_eq!(rendered.plan, format!("Create a plan for {TEAM}"));
    assert_eq!(rendered.plan_update, format!("Revise the plan for {TEAM}"));
}

#[tokio::test]
async fn full_task_ledger_override_renders_only_the_requested_context() {
    let prompts = MagenticPrompts {
        task_ledger_full: "{task} | {team} | {facts} | {plan}".to_owned(),
        ..MagenticPrompts::default()
    };
    let prompt = render(TASK, prompts, "Esperanto").await.full;
    let expected = format!("{TASK} | {TEAM} | UNIQUE_FACTS_TEXT | UNIQUE_PLAN_TEXT");
    assert_eq!(prompt, expected);
}

#[tokio::test]
async fn progress_ledger_override_injects_schema_via_placeholder() {
    let prompts = MagenticPrompts {
        progress_ledger: "CUSTOM ledger for {task} as {\"json\": 1}\n{schema}".to_owned(),
        ..MagenticPrompts::default()
    };
    let prompt = render(TASK, prompts, "").await.progress;
    let start = format!("CUSTOM ledger for {TASK} as {{\"json\": 1}}\n{{");
    assert!(prompt.starts_with(&start), "{prompt}");
    check(&prompt, &["next_speaker", "instruction_or_question"]);
}

#[tokio::test]
async fn substitute_does_not_re_expand_inserted_content() {
    let task = "Design a {schema} for the {team} data";
    let prompt = render(task, MagenticPrompts::default(), "").await.progress;
    check(&prompt, &[task, TEAM, "\"next_speaker\": {"]);
}

#[tokio::test]
async fn default_prompts_are_the_public_magentic_default_prompts() {
    let (rendered, prompts) = (usual("").await, MagenticPrompts::default());
    assert_eq!(
        rendered.facts,
        prompts.task_ledger_facts.replace("{task}", TASK)
    );
    let last = prompts.final_answer.replace("{task}", TASK);
    assert_eq!(rendered.final_answer, last);
}

#[test]
fn magentic_default_prompts_expose_expected_placeholders() {
    let prompts = MagenticPrompts::default();
    check(&prompts.task_ledger_facts, &["{task}"]);
    check(
        &prompts.task_ledger_facts_update,
        &["{task}", "{old_facts}"],
    );
    check(&prompts.task_ledger_plan, &["{team}"]);
    check(&prompts.task_ledger_plan_update, &["{team}"]);
    check(
        &prompts.task_ledger_full,
        &["{task}", "{team}", "{facts}", "{plan}"],
    );
    let places = ["{task}", "{team}", "{questions}", "{schema}"];
    check(&prompts.progress_ledger, &places);
    check(&prompts.final_answer, &["{task}"]);
}
