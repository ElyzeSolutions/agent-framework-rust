//! `If` and `ConditionGroup`: which branch comes next.

use agent_framework_core::types::Result;

use super::fields::Fields;
use super::term::Term;
use crate::value::Value;
use crate::workflow::{Call, Step};

/// The conditions of an action in order, each with the number of its branch.
pub(crate) struct Conditions(Vec<(usize, Term)>);

impl Conditions {
    /// The one condition of an `If`. Without a condition it is true.
    pub(crate) fn of_if(fields: Fields<'_>) -> Self {
        let condition = fields.condition("condition");
        Self(vec![(0, condition.unwrap_or(Term::Fixed(true.into())))])
    }

    /// The conditions of a `ConditionGroup`. A branch without a condition is never taken.
    pub(crate) fn of_group(fields: Fields<'_>, branches: &[Value]) -> Result<Self> {
        let mut conditions = Vec::with_capacity(branches.len());
        for (index, branch) in branches.iter().enumerate() {
            let record = branch.as_record();
            let record =
                record.ok_or_else(|| fields.error("each entry of 'conditions' must be a map"))?;
            if let Some(condition) = (Fields { record, ..fields }).condition("condition") {
                conditions.push((index, condition));
            }
        }
        Ok(Self(conditions))
    }
}

impl Conditions {
    /// Decides which way is next.
    pub(crate) fn run(&self, call: &mut Call) -> Result<Option<Step>> {
        for (index, condition) in &self.0 {
            if condition.value(&call.state)?.is_truthy() {
                return Ok(Some(Step::Branch {
                    index: Some(*index),
                }));
            }
        }
        Ok(Some(Step::Branch { index: None }))
    }
}
