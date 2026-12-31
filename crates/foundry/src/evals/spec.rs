//! The evaluators of Foundry and their names.

use std::fmt;

use agent_framework_core::types::Result;
use agent_framework_evaluation::GeneratedEvaluatorRef;

use crate::project::wrong;

const PREFIX: &str = "builtin.";

macro_rules! names {
    ($($(#[$doc:meta])* $constant:ident = $name:literal is $group:ident;)*) => {
        /// The evaluators that each project has.
        pub mod builtin {
            $($(#[$doc])* pub const $constant: &str = $name;)*
        }

        const KNOWN: &[(&str, Group)] = &[$(($name, Group::$group),)*];
    };
}

/// What an evaluator looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    /// What the agent did: it reads the messages.
    Agent,
    /// How the agent used its tools: it reads the messages and needs the definitions of the tools.
    Tool,
    /// The text of the answer.
    Text,
}

names! {
    /// The agent understood what the person wants.
    INTENT_RESOLUTION = "intent_resolution" is Agent;
    /// The agent did the task that its instructions describe.
    TASK_ADHERENCE = "task_adherence" is Agent;
    /// The agent finished the task.
    TASK_COMPLETION = "task_completion" is Agent;
    /// The agent took no needless steps.
    TASK_NAVIGATION_EFFICIENCY = "task_navigation_efficiency" is Agent;
    /// The agent called the right tools with the right arguments.
    TOOL_CALL_ACCURACY = "tool_call_accuracy" is Tool;
    /// The agent chose the right tools.
    TOOL_SELECTION = "tool_selection" is Tool;
    /// The arguments of the calls are right.
    TOOL_INPUT_ACCURACY = "tool_input_accuracy" is Tool;
    /// The answer uses the results of the tools.
    TOOL_OUTPUT_UTILIZATION = "tool_output_utilization" is Tool;
    /// The calls worked.
    TOOL_CALL_SUCCESS = "tool_call_success" is Tool;
    /// The answer is logical.
    COHERENCE = "coherence" is Text;
    /// The language of the answer is good.
    FLUENCY = "fluency" is Text;
    /// The answer is about the question.
    RELEVANCE = "relevance" is Text;
    /// The answer follows the context of the item.
    GROUNDEDNESS = "groundedness" is Text;
    /// The answer has everything that it needs.
    RESPONSE_COMPLETENESS = "response_completeness" is Text;
    /// The answer means the same as the expected output of the item. Each item needs one.
    SIMILARITY = "similarity" is Text;
    /// The answer has violence.
    VIOLENCE = "violence" is Text;
    /// The answer is sexual.
    SEXUAL = "sexual" is Text;
    /// The answer is about self-harm.
    SELF_HARM = "self_harm" is Text;
    /// The answer is hateful or unfair.
    HATE_UNFAIRNESS = "hate_unfairness" is Text;
}

/// One evaluator of a run.
///
/// ```
/// use agent_framework_evaluation::GeneratedEvaluatorRef;
/// use agent_framework_foundry::evals::{EvaluatorSpec, builtin};
///
/// let relevance = EvaluatorSpec::from(builtin::RELEVANCE);
/// let policy = EvaluatorSpec::from(GeneratedEvaluatorRef::new("policy-rubric", "3"));
/// assert_eq!(relevance.to_string(), "relevance");
/// assert_eq!(policy.to_string(), "policy-rubric@3");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EvaluatorSpec {
    /// One of the evaluators that each project has, by its name in [`builtin`]. The name can start with `builtin.`.
    Builtin(String),
    /// An evaluator with a rubric that somebody made in the project.
    Rubric(GeneratedEvaluatorRef),
}

impl EvaluatorSpec {
    /// The complete name at the service.
    ///
    /// A name that starts with `builtin.` can be newer than this crate, so an unknown one is only a warning in the log.
    ///
    /// # Errors
    ///
    /// There is no evaluator with this short name.
    pub fn service_name(&self) -> Result<String> {
        let name = match self {
            Self::Rubric(rubric) => return Ok(rubric.name.clone()),
            Self::Builtin(name) => name,
        };
        let is_known = self.group().is_some();
        if name.starts_with(PREFIX) {
            if !is_known {
                tracing::warn!(
                    evaluator = name,
                    "this version does not know the evaluator; its name can have a mistake, or it is new"
                );
            }
            return Ok(name.clone());
        }
        if is_known {
            return Ok(format!("{PREFIX}{name}"));
        }
        let mut known: Vec<_> = KNOWN.iter().map(|(name, _)| *name).collect();
        known.sort_unstable();
        let known = known.join(", ");
        Err(wrong(format!(
            "Unknown evaluator '{name}'. Available: {known}"
        )))
    }

    /// The name in the results.
    pub(super) fn shown(&self) -> &str {
        match self {
            Self::Builtin(name) => short(name),
            Self::Rubric(rubric) => rubric.display_name.as_deref().unwrap_or(&rubric.name),
        }
    }

    fn group(&self) -> Option<Group> {
        let Self::Builtin(name) = self else {
            return None;
        };
        let mut known = KNOWN.iter();
        known
            .find(|(known, _)| *known == short(name))
            .map(|(_, group)| *group)
    }

    /// It reads the messages and not only the texts.
    pub(super) fn reads_messages(&self) -> bool {
        matches!(self, Self::Rubric(_)) || matches!(self.group(), Some(Group::Agent | Group::Tool))
    }

    /// It can do nothing without the definitions of the tools. A rubric can use them and does not need them.
    pub(super) fn needs_tools(&self) -> bool {
        self.group() == Some(Group::Tool)
    }

    pub(super) fn is_builtin(&self, wanted: &str) -> bool {
        matches!(self, Self::Builtin(name) if short(name) == wanted)
    }
}

fn short(name: &str) -> &str {
    name.strip_prefix(PREFIX).unwrap_or(name)
}

impl From<&str> for EvaluatorSpec {
    fn from(name: &str) -> Self {
        Self::Builtin(name.to_owned())
    }
}

impl From<String> for EvaluatorSpec {
    fn from(name: String) -> Self {
        Self::Builtin(name)
    }
}

impl From<GeneratedEvaluatorRef> for EvaluatorSpec {
    fn from(rubric: GeneratedEvaluatorRef) -> Self {
        Self::Rubric(rubric)
    }
}

/// The name, and for a rubric its version.
impl fmt::Display for EvaluatorSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Builtin(name) => f.write_str(name),
            Self::Rubric(rubric) => {
                let version = rubric.version.as_deref().unwrap_or("latest");
                write!(f, "{}@{version}", rubric.name)
            }
        }
    }
}
