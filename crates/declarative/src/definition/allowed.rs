//! The values that a definition may read as `Env.NAME`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use agent_framework_core::{Environment, Secret};

use crate::formula::{Formula, FormulaError};
use crate::state::calls_in;
use crate::value::{Record, Value};

/// The values that a definition may read as `=Env.NAME`. Without any, a definition sees no variable at all.
///
/// A definition never reads the environment of the process by itself: the program names each variable.
///
/// ```
/// use agent_framework_core::Environment;
/// use agent_framework_declarative::AllowedValues;
///
/// let environment = Environment::empty().with("ENDPOINT", "https://example.com").with("PASSWORD", "x");
/// let allowed = AllowedValues::none()
///     .allow(&environment, ["ENDPOINT"])
///     .with("REGION", "west");
/// assert_eq!(allowed.names().collect::<Vec<_>>(), ["ENDPOINT", "REGION"]);
/// ```
#[derive(Clone, Default)]
pub struct AllowedValues(BTreeMap<String, Secret>);

impl AllowedValues {
    /// No value. A definition cannot use `Env`.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// Adds a value.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: impl Into<Secret>) -> Self {
        self.0.insert(name.into(), value.into());
        self
    }

    /// Adds these variables of an environment. A variable that is not set is left out.
    #[must_use]
    pub fn allow<N: Into<String>>(
        mut self,
        environment: &Environment,
        names: impl IntoIterator<Item = N>,
    ) -> Self {
        for name in names {
            let name = name.into();
            if let Some(value) = environment.get(&name) {
                self.0.insert(name, value.into());
            }
        }
        self
    }

    /// The names, in the order of the alphabet.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// The names that the formulas of a definition read as `Env.NAME`. The program can compare them with what it allows.
    ///
    /// ```
    /// use agent_framework_declarative::{AllowedValues, from_yaml};
    ///
    /// let definition = from_yaml("url: =Env.ENDPOINT & \"/v1\"\nnote: Env.OTHER is no formula")?;
    /// assert!(AllowedValues::names_in(&definition).iter().eq(["ENDPOINT"]));
    /// # Ok::<(), agent_framework_core::types::Error>(())
    /// ```
    #[must_use]
    pub fn names_in(definition: &Value) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        add_names(definition, &mut names);
        names
    }

    /// The values for a formula.
    pub(crate) fn to_record(&self) -> Record {
        let values = self.0.iter();
        values
            .map(|(name, value)| (name.as_str(), value.expose()))
            .collect()
    }

    /// The value of a formula of an agent definition. It sees `Env` when there is an allowed value, and nothing else.
    pub(crate) fn evaluate(&self, formula: &Formula) -> Result<Value, FormulaError> {
        let mut names = Record::new();
        if !self.0.is_empty() && formula.reads("Env") {
            names.insert("Env", self.to_record());
        }
        formula.evaluate(&names)
    }
}

fn add_names(value: &Value, names: &mut BTreeSet<String>) {
    match value {
        Value::Text(text) => {
            let calls = match Formula::of(text) {
                Some(formula) => formula.into_iter().collect(),
                None => calls_in(text),
            };
            for formula in &calls {
                formula.add_fields_of("Env", names);
            }
        }
        Value::Record(record) => record.iter().for_each(|(_, value)| add_names(value, names)),
        Value::Table(rows) => rows.iter().for_each(|row| add_names(row, names)),
        _ => {}
    }
}

/// Each value can be a secret, so only the names are shown.
impl fmt::Debug for AllowedValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}
