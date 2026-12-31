//! The variables of a workflow.

mod path;
mod size;
mod store;
mod template;

use std::fmt;

use agent_framework_core::types::Result;

use crate::definition::AllowedValues;
use crate::formula::{Formula, Names};
use crate::value::{Record, Value};
use size::Size;

pub use size::StateLimits;

/// The variables of a workflow, in scopes:
///
/// - `Workflow.Inputs`: what the workflow got. Nothing can change it.
/// - `Workflow.Outputs`: what the workflow gives.
/// - `Local`: variables of the author.
/// - `System`: the id of the conversation, the last message, and the other conversations.
/// - `Agent`: what the last agent said.
/// - `Conversation`: the messages.
/// - each other first name is a scope of the author.
///
/// ```
/// use agent_framework_declarative::{Record, WorkflowState};
///
/// let mut state = WorkflowState::new(Record::new().with("name", "World"))?;
/// state.set("Local.count", 2)?;
/// assert_eq!(state.eval("=\"Hello \" & Workflow.Inputs.name")?, "Hello World".into());
/// assert_eq!(state.interpolate("{Local.count} of {Local.all}"), "2 of ");
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
#[derive(Clone)]
pub struct WorkflowState {
    data: Record,
    /// The size of `data`. It changes with each write, so that a write does not read the whole state.
    size: Size,
    limits: StateLimits,
    values: AllowedValues,
}

impl WorkflowState {
    /// A new state with the inputs of a workflow and a new conversation.
    ///
    /// # Errors
    ///
    /// The inputs are too large.
    pub fn new(inputs: Record) -> Result<Self> {
        Self::with_limits(inputs, StateLimits::default())
    }

    /// The same with own limits.
    ///
    /// # Errors
    ///
    /// The inputs are too large.
    pub fn with_limits(inputs: Record, limits: StateLimits) -> Result<Self> {
        Self::of_data(store::new_data(inputs), limits)
    }

    fn of_data(data: Record, limits: StateLimits) -> Result<Self> {
        let size = store::measure(&data, limits)?;
        Ok(Self {
            data,
            size,
            limits,
            values: AllowedValues::none(),
        })
    }

    /// The values that a formula may read as `Env.NAME`. They are no part of the state, so nothing saves them.
    #[must_use]
    pub fn allowed_values(mut self, values: AllowedValues) -> Self {
        self.values = values;
        self
    }

    /// The value of a path. Nothing: it is not there, or the path is wrong.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&Value> {
        path::find(&self.data, &path::segments(path).ok()?)
    }

    /// Sets the value of a path. New records come into being on the way.
    ///
    /// # Errors
    ///
    /// The path is wrong, nobody may change it, or the state gets too large. Then nothing has changed.
    pub fn set(&mut self, path: &str, value: impl Into<Value>) -> Result<()> {
        let segments = path::writable(path)?;
        self.write(&segments, value.into())
    }

    /// Adds a value to a table. Nothing at this path makes a new table.
    ///
    /// # Errors
    ///
    /// As for [`Self::set`], or the path has another value.
    pub fn append(&mut self, path: &str, value: impl Into<Value>) -> Result<()> {
        let segments = path::writable(path)?;
        let value = value.into();
        match path::find(&self.data, &segments) {
            None | Some(Value::Blank) => return self.write(&segments, Value::Table(vec![value])),
            Some(Value::Table(_)) => {}
            Some(_) => {
                let message = format!("Cannot append to non-list at path '{path}'");
                return Err(path::invalid(message));
            }
        }
        let mut size = self.size;
        size.add(self.limits.measure(&value, level(&segments) + 1)?);
        self.limits.check(size)?;
        if let Value::Table(rows) = path::place(&mut self.data, &segments)? {
            rows.push(value);
            self.size = size;
        }
        Ok(())
    }

    /// Writes to a place in the data, without the rules for an author.
    fn write(&mut self, segments: &[&str], value: Value) -> Result<()> {
        let mut size = self.size;
        if let Some(old) = path::find(&self.data, segments) {
            size.subtract(self.limits.measure(old, 0)?);
        }
        for (index, name) in path::missing(&self.data, segments)?.iter().enumerate() {
            size.add(Size::of(name));
            if index > 0 {
                // The record around this name is new, too.
                size.add(self.limits.measure(&Value::Blank, 0)?);
            }
        }
        size.add(self.limits.measure(&value, level(segments))?);
        self.limits.check(size)?;
        *path::place(&mut self.data, segments)? = value;
        self.size = size;
        Ok(())
    }

    fn scope(&self, segments: &[&str]) -> &Record {
        static EMPTY: std::sync::LazyLock<Record> = std::sync::LazyLock::new(Record::new);
        let scope = path::find(&self.data, segments).and_then(Value::as_record);
        scope.unwrap_or(&EMPTY)
    }

    /// What the workflow got.
    #[must_use]
    pub fn inputs(&self) -> &Record {
        self.scope(&["Workflow", "Inputs"])
    }

    /// What the workflow gives.
    #[must_use]
    pub fn outputs(&self) -> &Record {
        self.scope(&["Workflow", "Outputs"])
    }

    /// The variables of the author.
    #[must_use]
    pub fn local(&self) -> &Record {
        self.scope(&["Local"])
    }

    /// What the framework knows about the run.
    #[must_use]
    pub fn system(&self) -> &Record {
        self.scope(&["System"])
    }

    /// The result of the last agent.
    #[must_use]
    pub fn agent(&self) -> &Record {
        self.scope(&["Agent"])
    }

    /// The conversation.
    #[must_use]
    pub fn conversation(&self) -> &Record {
        self.scope(&["Conversation"])
    }

    /// The id of the conversation.
    #[must_use]
    pub fn conversation_id(&self) -> Option<&str> {
        self.system().get("ConversationId")?.as_text()
    }

    /// Replaces the result of the last agent. An empty record forgets it.
    ///
    /// # Errors
    ///
    /// The state gets too large.
    pub fn set_agent(&mut self, result: Record) -> Result<()> {
        self.write(&["Agent"], result.into())
    }

    /// Forgets the variables of the author.
    ///
    /// # Errors
    ///
    /// None in practice: the state gets smaller.
    pub fn clear_local(&mut self) -> Result<()> {
        self.write(&["Local"], Record::new().into())
    }

    /// Adds a message to the conversation.
    ///
    /// # Errors
    ///
    /// The state gets too large.
    pub fn add_message(&mut self, message: impl Into<Value>) -> Result<()> {
        let message = message.into();
        self.append("Conversation.messages", message.clone())?;
        self.append("Conversation.history", message)
    }

    /// The value of a text of a definition: of its formula when it starts with `=`, else the text itself.
    ///
    /// A name that is not there is blank.
    ///
    /// # Errors
    ///
    /// The text is no formula, or the formula has no value.
    pub fn eval(&self, text: &str) -> Result<Value> {
        let Some(formula) = Formula::of(text) else {
            return Ok(text.into());
        };
        let formula = formula?;
        let env = formula
            .reads("Env")
            .then(|| self.values.to_record())
            .filter(|values| !values.is_empty());
        let names = Scopes {
            state: self,
            env: env.map(Value::Record),
        };
        Ok(formula.evaluate_in(&names)?)
    }

    /// The same for each text in a value of a definition.
    ///
    /// # Errors
    ///
    /// As for [`Self::eval`].
    pub fn eval_all(&self, value: &Value) -> Result<Value> {
        Ok(match value {
            Value::Text(text) => self.eval(text)?,
            Value::Record(record) => {
                let mut result = Record::new();
                for (name, value) in record.iter() {
                    result.insert(name, self.eval_all(value)?);
                }
                Value::Record(result)
            }
            Value::Table(rows) => {
                let rows = rows.iter().map(|row| self.eval_all(row));
                Value::Table(rows.collect::<Result<_>>()?)
            }
            value => value.clone(),
        })
    }

    /// Puts the value of each `{Local.name}` into a text. Nothing is empty, a record or a table is JSON.
    ///
    /// Braces with other contents stay as they are, and a value is never read as a template.
    #[must_use]
    pub fn interpolate(&self, template: &str) -> String {
        template::fill(template, |path| {
            let value = self.get(path);
            value.map_or_else(String::new, |value| value.to_text().into_owned())
        })
    }

    /// Everything that a formula can read, without `Env`.
    #[must_use]
    pub fn names(&self) -> Record {
        let mut names = self.data.clone();
        names.remove(store::LOOPS);
        let custom = names.remove("Custom");
        names.insert("inputs", self.inputs().clone());
        if let Some(Value::Record(custom)) = custom {
            for (name, value) in custom {
                names.insert(name, value);
            }
        }
        names
    }
}

/// The level of a value at the end of this way. `Workflow` is no level of its own in the saved form.
fn level(segments: &[&str]) -> usize {
    let is_workflow = segments.first() == Some(&"Workflow");
    segments.len() - usize::from(is_workflow)
}

/// The names of a formula in a workflow. Nothing is copied.
struct Scopes<'s> {
    state: &'s WorkflowState,
    env: Option<Value>,
}

impl Names for Scopes<'_> {
    fn find(&self, name: &str) -> Option<&Value> {
        if name == "Env" && self.env.is_some() {
            return self.env.as_ref();
        }
        let data = &self.state.data;
        let custom = data.get("Custom").and_then(|custom| custom.get(name));
        custom.or_else(|| match name {
            "inputs" => data.get("Workflow")?.get("Inputs"),
            "Workflow" => data.get(name),
            _ if path::SCOPES.contains(&name) => data.get(name),
            _ => None,
        })
    }
}

/// A value can be a secret, so only the names are shown.
impl fmt::Debug for WorkflowState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = |scope: &Record| {
            let names = scope.iter().map(|(name, _)| name.to_owned());
            names.collect::<Vec<_>>()
        };
        f.debug_struct("WorkflowState")
            .field("inputs", &names(self.inputs()))
            .field("outputs", &names(self.outputs()))
            .field("local", &names(self.local()))
            .finish_non_exhaustive()
    }
}
