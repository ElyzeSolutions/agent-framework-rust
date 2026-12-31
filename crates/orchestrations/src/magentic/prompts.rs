//! What the standard manager says to its agent.

/// The prompts of a [`StandardMagenticManager`](crate::StandardMagenticManager). The usual ones are in English.
///
/// Each prompt can have places such as `{task}`, which the manager fills. Other text in braces stays as it is, so a prompt can show JSON.
/// The manager also never fills a place inside of a task or an answer.
///
/// ```
/// use agent_framework_orchestrations::MagenticPrompts;
///
/// let prompts = MagenticPrompts {
///     final_answer: "Answer this request in one sentence: {task}".to_owned(),
///     ..MagenticPrompts::default()
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagenticPrompts {
    /// Asks what is known about the task. Place: `{task}`.
    pub task_ledger_facts: String,
    /// Asks for the first plan. Place: `{team}`.
    pub task_ledger_plan: String,
    /// Joins the facts and the plan. The agent does not answer it: it is the plan that events and persons see. Places: `{task}`,
    /// `{team}`, `{facts}`, `{plan}`.
    pub task_ledger_full: String,
    /// Asks for better facts after a reset or a review. Places: `{task}`, `{old_facts}`.
    pub task_ledger_facts_update: String,
    /// Asks for a better plan after a reset or a review. Place: `{team}`.
    pub task_ledger_plan_update: String,
    /// Asks who speaks next, as JSON. Places: `{task}`, `{team}`, `{names}`, `{questions}` and `{schema}`. Keep `{schema}`, or tell the
    /// agent the form of the JSON yourself.
    pub progress_ledger: String,
    /// Asks for the final answer. Place: `{task}`.
    pub final_answer: String,
}

impl Default for MagenticPrompts {
    fn default() -> Self {
        Self {
            task_ledger_facts: include_str!("prompts/facts.txt").to_owned(),
            task_ledger_plan: include_str!("prompts/plan.txt").to_owned(),
            task_ledger_full: include_str!("prompts/full.txt").to_owned(),
            task_ledger_facts_update: include_str!("prompts/facts_update.txt").to_owned(),
            task_ledger_plan_update: include_str!("prompts/plan_update.txt").to_owned(),
            progress_ledger: include_str!("prompts/progress.txt").to_owned(),
            final_answer: include_str!("prompts/final_answer.txt").to_owned(),
        }
    }
}

const QUESTIONS: &str = include_str!("prompts/questions.txt");
const SCHEMA: &str = include_str!("prompts/schema.txt");

/// The questions about the progress, and the form of the answer.
pub(super) fn questions(names: &str) -> (String, String) {
    let names = [("names", names)];
    (fill(QUESTIONS, &names), fill(SCHEMA, &names))
}

/// Fills the places of a prompt, in one pass: a place inside of a value stays as it is.
pub(super) fn fill(prompt: &str, values: &[(&str, &str)]) -> String {
    let mut filled = String::with_capacity(prompt.len());
    let mut rest = prompt;
    while let Some((before, after)) = rest.split_once('{') {
        filled.push_str(before);
        let end = after.find(|letter: char| !letter.is_alphanumeric() && letter != '_');
        let (name, end) = after.split_at(end.unwrap_or(after.len()));
        let mut values = values.iter().filter(|(known, _)| *known == name);
        let value = values.next().map(|(_, value)| *value);
        let value = value.zip(end.strip_prefix('}'));
        if let Some((value, after)) = value {
            filled.push_str(value);
            rest = after;
        } else {
            filled.push('{');
            rest = after;
        }
    }
    filled.push_str(rest);
    filled
}

/// Says in which language the agent writes.
pub(super) fn in_language(prompt: &str, language: Option<&str>) -> String {
    match language {
        Some(language) => format!(
            "{prompt}\n\nWrite your entire response in {language}, including any section headings or labels. Do not use any other language."
        ),
        None => prompt.to_owned(),
    }
}

/// The same for the JSON with the progress.
pub(super) fn json_in_language(prompt: &str, language: Option<&str>) -> String {
    match language {
        Some(language) => format!(
            "{prompt}\n\nWhen filling in the JSON, write every \"reason\" value and the \"instruction_or_question\" answer in {language}. \
             Do not translate the JSON keys - they must remain exactly as shown above. The \"next_speaker\" answer must remain exactly one \
             of the provided team member names and must not be translated."
        ),
        None => prompt.to_owned(),
    }
}
