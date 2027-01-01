//! Turns tools into questions, and the answers into a call.
//!
//! The model cannot write arguments. So a tool fits only when each argument has a fixed list of values: a constant, an enum, a `bool`, or a
//! list of enum values. One more question asks which tool the model wants. A tool that does not fit is left out with a warning.

mod argument;
mod schema;
mod tool;

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::telemetry::log_private;
use agent_framework_core::types::{Error, JsonMap, Letters, spaced_json};
use agent_framework_core::{Tool, ToolChoice, ToolMode};
use serde_json::{Value, json};

use crate::errors::{wrong_answer, wrong_request};
use crate::{Question, Questions, SystemOneResponse};
use tool::PlannedTool;

/// The start of the names of all questions about tools. A program cannot use it.
pub const PREFIX: &str = "__af_tool__";
/// The most tools that a request can choose from.
pub const MOST_TOOLS: usize = 32;
/// The most questions about tools in one request.
pub const MOST_QUESTIONS: usize = 128;
/// The most arguments of a tool.
pub const MOST_ARGUMENTS: usize = 64;
/// The most values of an argument.
pub const MOST_VALUES: usize = 64;

/// The label for no tool.
const NO_TOOL: &str = "none";

/// The earlier calls of this turn: the arguments of each call, by the name of its tool.
pub type PreviousCalls = BTreeMap<String, Vec<JsonMap>>;

/// Why a tool does not fit.
struct Unfit(String);

impl<T: Into<String>> From<T> for Unfit {
    fn from(text: T) -> Self {
        Self(text.into())
    }
}

/// Why a tool has no plan.
enum Refusal {
    /// The tool does not fit. The others can still go.
    Tool(Unfit),
    /// The whole request is too large.
    Request(Error),
}

impl<T: Into<Unfit>> From<T> for Refusal {
    fn from(unfit: T) -> Self {
        Self::Tool(unfit.into())
    }
}

/// Counts questions before they are made, so a hostile schema costs no memory.
#[derive(Clone, Copy, Default)]
struct Budget(usize);

impl Budget {
    fn reserve(&mut self, count: usize) -> Result<(), Refusal> {
        self.0 = self.0.saturating_add(count);
        if self.0 <= MOST_QUESTIONS {
            return Ok(());
        }
        let text = format!(
            "TypeSafe tool schemas require more than {MOST_QUESTIONS} internal questions. Narrow the available tools."
        );
        Err(Refusal::Request(wrong_request(text)))
    }
}

/// The questions about the tools of one request, and how to read their answers.
pub struct ToolCallPlan {
    questions: Questions,
    tools: Vec<PlannedTool>,
    /// Without it, the model must call the first tool.
    route: Option<String>,
    /// The model could say that it wants no tool.
    offers_none: bool,
}

impl ToolCallPlan {
    /// Makes the questions. `None`: the model calls no tool.
    ///
    /// # Errors
    ///
    /// A question of the program has a reserved name, the choice of the tool cannot be met, or there are too many tools or questions.
    pub fn new(
        tools: &[Tool],
        choice: &ToolChoice,
        own_questions: &Questions,
        previous: &PreviousCalls,
    ) -> Result<Option<Self>, Error> {
        refuse_reserved(own_questions)?;
        let is_required = choice.mode() == ToolMode::Required;
        if choice.mode() == ToolMode::None {
            return Ok(None);
        }
        if tools.is_empty() {
            return if is_required {
                let text = "TypeSafe tool_choice is required, but no tools are available.";
                Err(wrong_request(text))
            } else {
                Ok(None)
            };
        }
        let chosen = choose(tools, choice)?;
        let mut budget = Budget::default();
        let mut planned = Vec::new();
        let mut unfit = Vec::new();
        for (index, tool) in chosen.into_iter().enumerate() {
            let mut own = budget;
            let calls = previous.get(tool.name()).map_or_default(Vec::as_slice);
            match PlannedTool::new(tool, index, calls, &mut own) {
                Ok(tool) => {
                    planned.push(tool);
                    budget = own;
                }
                Err(Refusal::Request(error)) => return Err(error),
                Err(Refusal::Tool(Unfit(reason))) => {
                    let name = tool.name();
                    tracing::warn!(tool = name, reason = %log_private(&reason), "Excluding unsupported TypeSafe tool");
                    unfit.push(format!("{name}: {reason}"));
                }
            }
        }
        if planned.is_empty() {
            if !is_required {
                return Ok(None);
            }
            let text = format!(
                "TypeSafe tool_choice is required, but no supported tools remain. {}",
                unfit.join("; ")
            );
            return Err(wrong_request(text.trim_end()));
        }
        let mut questions = Questions::new();
        let mut route = None;
        if !is_required || planned.len() > 1 {
            if let Err(Refusal::Request(error)) = budget.reserve(1) {
                return Err(error);
            }
            let name = format!("{PREFIX}.route");
            questions = questions.with(name.clone(), ask_route(&planned, previous, is_required));
            route = Some(name);
        }
        for tool in &mut planned {
            questions.extend(&std::mem::take(&mut tool.questions));
        }
        Ok(Some(Self {
            questions,
            tools: planned,
            route,
            offers_none: !is_required,
        }))
    }

    /// The questions about the tools.
    #[must_use]
    pub fn questions(&self) -> &Questions {
        &self.questions
    }

    /// The names of the tools that fit.
    pub fn tool_names(&self) -> impl Iterator<Item = &str> {
        self.tools.iter().map(|tool| tool.name.as_str())
    }

    /// Reads the call: the name of the tool and its arguments. `None`: the model wants no tool.
    ///
    /// # Errors
    ///
    /// An answer is missing, or it has a label that nobody asked for.
    pub fn read(&self, answers: &SystemOneResponse) -> Result<Option<(&str, JsonMap)>, Error> {
        let tool = match &self.route {
            None => self.tools.first(),
            Some(question) => {
                let label = choice_of(answers, question)?;
                if self.offers_none && label == NO_TOOL {
                    return Ok(None);
                }
                let tool = self.tools.iter().find(|tool| tool.label == label);
                let unknown = || format!("TypeSafe returned unknown tool route '{label}'.");
                Some(tool.ok_or_else(|| wrong_answer(unknown()))?)
            }
        };
        tool.map(|tool| Ok((tool.name.as_str(), tool.read(answers)?)))
            .transpose()
    }
}

/// A question of the program with a reserved name would mix with the ones about tools.
pub(crate) fn refuse_reserved(questions: &Questions) -> Result<(), Error> {
    let reserved = questions.names().filter(|name| name.starts_with(PREFIX));
    let reserved: Vec<_> = reserved.collect();
    if reserved.is_empty() {
        return Ok(());
    }
    let names = reserved.join(", ");
    let text = format!("TypeSafe question IDs starting with '{PREFIX}' are reserved: {names}.");
    Err(wrong_request(text))
}

fn choose<'a>(tools: &'a [Tool], choice: &ToolChoice) -> Result<Vec<&'a Tool>, Error> {
    let allowed: Option<BTreeSet<_>> = choice
        .allowed()
        .map(|names| names.iter().map(String::as_str).collect());
    let is_chosen = |tool: &&Tool| {
        let name = tool.name();
        allowed.as_ref().is_none_or(|names| names.contains(name))
            && choice.function_name().is_none_or(|only| only == name)
    };
    let chosen: Vec<_> = tools.iter().filter(is_chosen).collect();
    if let Some(name) = choice.function_name().filter(|_| chosen.is_empty()) {
        let text = format!("Required TypeSafe tool '{name}' is unavailable.");
        return Err(wrong_request(text));
    }
    if chosen.len() > MOST_TOOLS {
        let text = format!(
            "TypeSafe supports at most {MOST_TOOLS} routable tools per request. Name the tools that the model may use in the tool choice."
        );
        return Err(wrong_request(text));
    }
    Ok(chosen)
}

fn ask_route(tools: &[PlannedTool], previous: &PreviousCalls, is_required: bool) -> Question {
    let describe = |tool: &PlannedTool| {
        let name = &tool.name;
        let mut text = if tool.description.is_empty() {
            format!("Call the '{name}' tool.")
        } else {
            format!("Tool '{name}': {}", tool.description)
        };
        if let Some(calls) = previous.get(name).filter(|calls| !calls.is_empty()) {
            text = format!(
                "{text} Call this tool again only if the latest user request still needs a distinct execution. Do not repeat argument sets already called this turn: {}.",
                describe_value(&json!(calls))
            );
        }
        (tool.label.clone(), text)
    };
    let mut criteria: Vec<_> = tools.iter().map(describe).collect();
    if !is_required {
        let text = "Do not call a tool because all requested tool actions are already satisfied, or because no tool is needed.";
        criteria.push((NO_TOOL.to_owned(), text.to_owned()));
    }
    Question::choice(criteria)
        .with_instructions("Which available tool, if any, should handle the latest user request?")
}

/// A value for the model.
fn describe_value(value: &Value) -> String {
    spaced_json(value, Letters::Unicode, true)
}

fn choice_of<'a>(answers: &'a SystemOneResponse, question: &str) -> Result<&'a str, Error> {
    let missing = || format!("TypeSafe response is missing Choice answer '{question}'.");
    answers
        .choice(question)
        .ok_or_else(|| wrong_answer(missing()))
}

/// Whether the model said yes.
fn is_yes(answers: &SystemOneResponse, question: &str) -> Result<bool, Error> {
    let missing = || format!("TypeSafe response is missing Noul answer '{question}'.");
    let answer = answers.noul(question);
    Ok(answer.ok_or_else(|| wrong_answer(missing()))? > 0.5)
}
