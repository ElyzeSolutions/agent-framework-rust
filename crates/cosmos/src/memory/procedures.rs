//! Which procedures apply to a task, and how they look for the model. The rules are the ones of the Python toolkit.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fmt::Write;

use serde_json::Value;

const STOP_WORDS: [&str; 19] = [
    "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "in", "is", "it", "of", "on",
    "or", "the", "to", "with",
];

fn words(text: &str) -> BTreeSet<String> {
    let text = text.to_lowercase();
    text.split(|letter: char| !(letter.is_ascii_digit() || letter.is_ascii_lowercase()))
        .filter(|word| !word.is_empty() && !STOP_WORDS.contains(word))
        .map(str::to_owned)
        .collect()
}

fn text<'a>(document: &'a Value, name: &str) -> Option<&'a str> {
    document.get(name)?.as_str()
}

fn number(document: &Value, name: &str) -> i64 {
    let value = document.get(name);
    let parsed = || value?.as_str()?.trim().parse().ok();
    value
        .and_then(Value::as_i64)
        .or_else(parsed)
        .unwrap_or_default()
}

/// The highest priority first, then who said it, then the name.
fn order(procedure: &Value) -> (Reverse<i64>, Reverse<u8>, String) {
    let authority = match text(procedure, "source_authority") {
        Some("mandatory") => 3,
        Some("high") => 2,
        Some("medium") => 1,
        _ => 0,
    };
    let name = text(procedure, "name").unwrap_or_default().to_lowercase();
    (
        Reverse(number(procedure, "priority")),
        Reverse(authority),
        name,
    )
}

/// A rule for each task of the person.
fn is_policy(procedure: &Value) -> bool {
    matches!(
        text(procedure, "procedure_kind"),
        Some("behavioral_policy" | "decision_rule")
    ) && matches!(text(procedure, "scope_type"), Some("global" | "user"))
}

/// A way to do a task, when it has a word in common with this one.
fn fits_task(procedure: &Value, task: &BTreeSet<String>) -> bool {
    let is_for_tasks = matches!(
        text(procedure, "procedure_kind"),
        Some("workflow" | "recovery_strategy" | "tool_usage")
    );
    let conditions = procedure
        .get("activation_conditions")
        .and_then(Value::as_array);
    let mut searchable = conditions
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .chain(text(procedure, "retrieval_text"));
    is_for_tasks && searchable.any(|text| !words(text).is_disjoint(task))
}

/// Writes the procedures that apply. The text is empty when there are none.
pub(super) fn compile(mut procedures: Vec<Value>, task: &str) -> String {
    procedures.sort_by_cached_key(order);
    let task = words(task);
    let (policies, others): (Vec<_>, Vec<_>) = procedures.into_iter().partition(is_policy);
    let tasks: Vec<_> = others
        .into_iter()
        .filter(|one| fits_task(one, &task))
        .collect();
    if policies.is_empty() && tasks.is_empty() {
        return String::new();
    }
    let name = |one: &Value| text(one, "name").unwrap_or("Unnamed procedure").to_owned();
    let summary = |one: &Value| {
        let summary = text(one, "summary").or_else(|| text(one, "content"));
        summary.unwrap_or_default().to_owned()
    };
    let mut out = String::from("# Learned procedures");
    // Writing to a text never fails.
    if !policies.is_empty() {
        out.push_str("\n\n## Behavioral policies");
        for policy in &policies {
            let _ = write!(out, "\n- {}: {}", name(policy), summary(policy));
        }
    }
    if !tasks.is_empty() {
        out.push_str("\n\n## Task procedures");
        for procedure in &tasks {
            let _ = write!(out, "\n### {}", name(procedure));
            let summary = summary(procedure);
            if !summary.is_empty() {
                let _ = write!(out, "\nSummary: {summary}");
            }
            let steps = procedure.get("steps").and_then(Value::as_array);
            let mut steps: Vec<_> = steps
                .into_iter()
                .flatten()
                .filter(|step| step.is_object())
                .collect();
            steps.sort_by_key(|step| number(step, "sequence"));
            for (index, step) in steps.into_iter().enumerate() {
                let instruction = text(step, "instruction").unwrap_or_default();
                if !instruction.is_empty() {
                    let _ = write!(out, "\n{}. {instruction}", index + 1);
                }
            }
        }
    }
    out
}
