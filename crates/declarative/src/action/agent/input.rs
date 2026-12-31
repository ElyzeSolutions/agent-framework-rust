//! What an agent gets to read.

use agent_framework_core::types::Result;

use crate::action::fields::Fields;
use crate::action::term::Term;
use crate::formula::text_of_message;
use crate::state::WorkflowState;
use crate::value::{Record, Value};

/// The input of an agent in a definition.
#[derive(Default)]
pub(super) struct Input {
    arguments: Vec<(String, Term)>,
    messages: Option<Term>,
}

impl Input {
    /// Reads `input.arguments` and `input.messages`. An input that is no map is the message itself.
    pub(super) fn read(fields: Fields<'_>) -> Result<Self> {
        let Some(input) = fields.inner("input") else {
            let messages = fields.term("input")?;
            return Ok(Self {
                messages,
                ..Self::default()
            });
        };
        let arguments = match input.term("arguments")? {
            None => Vec::new(),
            Some(Term::Record(arguments)) => arguments,
            Some(_) => return Err(fields.error("the field 'input.arguments' must be a map")),
        };
        let messages = input.term("messages")?;
        Ok(Self {
            arguments,
            messages,
        })
    }

    /// The arguments, one in each line, and then the text of the message. Without both it is the last input of the user.
    pub(super) fn text(&self, state: &WorkflowState) -> Result<String> {
        let mut lines = Vec::with_capacity(self.arguments.len());
        for (name, value) in &self.arguments {
            lines.push(format!("{name}: {}", value.value(state)?.to_text()));
        }
        let text = match &self.messages {
            Some(messages) => match messages.value(state)? {
                Value::Table(rows) => rows.last().map_or_default(text_of_message),
                value if value.is_truthy() => text_of_message(&value),
                _ => String::new(),
            },
            None if lines.is_empty() => last_input(state),
            None => String::new(),
        };
        if !text.is_empty() {
            lines.push(text);
        }
        Ok(lines.join("\n"))
    }
}

/// The newest text that the user can have given.
fn last_input(state: &WorkflowState) -> String {
    let paths = ["Local.input", "Local.userInput", "System.LastMessage.Text"];
    let mut values = paths.iter().filter_map(|path| state.get(path));
    if let Some(value) = values.find(|value| value.is_truthy()) {
        return value.to_text().into_owned();
    }
    lines_of(state.inputs())
}

/// One value alone, or `name: value` in each line.
fn lines_of(inputs: &Record) -> String {
    let mut all = inputs.iter();
    if let (Some((_, value)), None) = (all.next(), all.next()) {
        return value.to_text().into_owned();
    }
    let lines = inputs
        .iter()
        .map(|(name, value)| format!("{name}: {}", value.to_text()));
    lines.collect::<Vec<_>>().join("\n")
}
