//! The variables of a workflow.

mod exact;
mod path;
mod size;
mod store;
mod talk;
mod template;

use std::borrow::Cow;
use std::fmt;

use agent_framework_core::types::Result;

use crate::definition::AllowedValues;
use crate::formula::{Formula, FormulaClock, FormulaRandom, Names, Sources};
use crate::value::{Record, Value};
use size::Size;
use template::Slot;
pub(crate) use template::{calls_in, check_template};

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
/// assert_eq!(state.interpolate("{Local.count} of {Local.all}")?, "2 of ");
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
#[derive(Clone)]
pub struct WorkflowState {
    data: Record,
    /// The size of `data`. It changes with each write, so that a write does not read the whole state.
    size: Size,
    limits: StateLimits,
    values: AllowedValues,
    clock: FormulaClock,
    random: FormulaRandom,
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
            clock: FormulaClock::system().clone(),
            random: FormulaRandom::default(),
        })
    }

    /// The values that a formula may read as `Env.NAME`. They are no part of the state, so nothing saves them.
    #[must_use]
    pub fn allowed_values(mut self, values: AllowedValues) -> Self {
        self.values = values;
        self
    }

    /// The clock and the time zone of the formulas. They are no part of the state.
    #[must_use]
    pub fn formula_clock(mut self, clock: FormulaClock) -> Self {
        self.clock = clock;
        self
    }

    /// The random numbers of the formulas. [`Self::to_json`] saves how many are used, so a state from a checkpoint goes on with the next
    /// one.
    #[must_use]
    pub fn formula_random(mut self, random: FormulaRandom) -> Self {
        self.random = random;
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
        self.push(&path::writable(path)?, value.into())
    }

    /// Adds a row to a table, without the rules for an author.
    fn push(&mut self, segments: &[&str], value: Value) -> Result<()> {
        match path::find(&self.data, segments) {
            None | Some(Value::Blank) => return self.write(segments, Value::Table(vec![value])),
            Some(Value::Table(_)) => {}
            Some(_) => {
                let path = segments.join(".");
                let message = format!("Cannot append to non-list at path '{path}'");
                return Err(path::invalid(message));
            }
        }
        let mut size = self.size;
        size.add(self.limits.measure(&value, level(segments) + 1)?);
        self.limits.check(size)?;
        if let Value::Table(rows) = path::place(&mut self.data, segments)? {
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

    /// Forgets the variables of the scope `Global`.
    pub(crate) fn clear_global(&mut self) -> Result<()> {
        if path::find(&self.data, &["Custom", "Global"]).is_some() {
            self.write(&["Custom", "Global"], Record::new().into())?;
        }
        Ok(())
    }

    /// Adds a message to the conversation.
    ///
    /// # Errors
    ///
    /// The state gets too large. Then nothing has changed.
    pub fn add_message(&mut self, message: impl Into<Value>) -> Result<()> {
        const MESSAGES: [&str; 2] = ["Conversation", "messages"];
        let message = message.into();
        let is_table = |value: Option<&Value>| value.is_some_and(|it| it.as_table().is_some());
        let had_table = is_table(path::find(&self.data, &MESSAGES));
        let size = self.size;
        self.push(&MESSAGES, message.clone())?;
        let end = self.push(&["Conversation", "history"], message);
        if end.is_err() {
            // The two lists have the same messages.
            let messages = path::place(&mut self.data, &MESSAGES)?;
            match messages {
                Value::Table(rows) if had_table => {
                    rows.pop();
                }
                messages => *messages = Value::Blank,
            }
            self.size = size;
        }
        end
    }

    /// The value of a text of a definition: of its formula when it starts with `=`, else the text itself.
    ///
    /// A name that is not there is blank.
    ///
    /// # Errors
    ///
    /// The text is no formula, or the formula has no value.
    pub fn eval(&self, text: &str) -> Result<Value> {
        match Formula::of(text) {
            Some(formula) => self.eval_formula(&formula?),
            None => Ok(text.into()),
        }
    }

    /// The value of a formula.
    pub(crate) fn eval_formula(&self, formula: &Formula) -> Result<Value> {
        let env = formula
            .reads("Env")
            .then(|| self.values.to_record())
            .filter(|values| !values.is_empty());
        let names = Scopes {
            state: self,
            env: env.map(Value::Record),
        };
        let sources = Sources {
            clock: &self.clock,
            random: &self.random,
        };
        Ok(formula.evaluate_in(&names, sources)?)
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

    /// Puts the value of each `{Local.name}` and of each call of a known function, as `{MessageText(Local.answer)}`, into a text.
    /// Nothing is empty, a record or a table is JSON.
    ///
    /// Braces with other contents stay as they are, and a value is never read as a template.
    ///
    /// # Errors
    ///
    /// The text gets longer than the limit for texts, or a function fails.
    pub fn interpolate(&self, template: &str) -> Result<String> {
        let limit = template.chars().count().max(self.limits.max_characters());
        let text = template::fill(template, limit, |slot| {
            Ok(match slot {
                Slot::Path(path) => self.get(path).map_or_default(Value::to_text),
                Slot::Call(call) => Cow::Owned(self.eval_formula(&call)?.to_text().into_owned()),
            })
        });
        text?.ok_or_else(|| path::invalid("The text of a template exceeds the text size budget"))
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

/// Checks that an action can write to this path.
///
/// # Errors
///
/// The path is wrong, only the program may change the value, or it is a whole scope.
pub(crate) fn check_writable(path: &str) -> Result<()> {
    path::writable(path).map(|_| ())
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
            // An older name for the variables of the author.
            "Topic" => data.get("Local"),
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
