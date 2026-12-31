//! `Foreach`: one round for each row of a table.

use std::sync::Arc;

use agent_framework_core::types::Result;

use super::fields::Fields;
use super::term::Term;
use crate::state::WorkflowState;
use crate::value::{Record, Value};
use crate::workflow::{Call, Step};

/// What both nodes of a loop know.
pub(crate) struct Loop {
    /// The id of the first node. The state keeps the place of the loop under it.
    id: String,
    source: Term,
    item: String,
    index: Option<String>,
}

impl Loop {
    /// Reads `source` with `itemName` and `indexName`, or `items` with `value` and `index`, which name whole variables.
    pub(crate) fn read(fields: Fields<'_>, id: &str) -> Result<Arc<Self>> {
        let source = match fields.first(&["source", "items"]) {
            Some((name, _)) => fields.term_or_blank(name)?,
            None => Term::Fixed(Value::Blank),
        };
        let local = |name: &str| {
            let path = format!("Local.{name}");
            let checked = crate::state::check_writable(&path);
            checked.map(|()| path).map_err(|error| fields.error(error))
        };
        let item = match (fields.text("itemName"), fields.variable("value")?) {
            (Some(name), _) => local(name)?,
            (None, Some(path)) => path,
            (None, None) => local("item")?,
        };
        let index = match (fields.get("indexName"), fields.variable("index")?) {
            (Some(name), _) => Some(local(name.as_text().unwrap_or("index"))?),
            (None, path) => path,
        };
        Ok(Arc::new(Self {
            id: id.to_owned(),
            source,
            item,
            index,
        }))
    }

    /// Gives the variables their values for this round and remembers the place.
    fn go_to(&self, state: &mut WorkflowState, at: usize, items: Vec<Value>) -> Result<Step> {
        let Some(item) = items.get(at).cloned() else {
            state.set_loop_place(&self.id, Value::Blank)?;
            return Ok(Step::Loop { has_next: false });
        };
        let place = Record::new()
            .with("index", at)
            .with("length", items.len())
            .with("items", Value::Table(items));
        state.set_loop_place(&self.id, place)?;
        state.set(&self.item, item)?;
        if let Some(index) = &self.index {
            state.set(index, at)?;
        }
        Ok(Step::Loop { has_next: true })
    }
}

/// The node before the first round.
pub(crate) struct Start(pub(crate) Arc<Loop>);

impl Start {
    /// Decides which way is next.
    pub(crate) fn run(&self, call: &mut Call) -> Result<Option<Step>> {
        let items = match self.0.source.value(&call.state)? {
            Value::Table(items) => items,
            value if value.is_truthy() => vec![value],
            _ => Vec::new(),
        };
        self.0.go_to(&mut call.state, 0, items).map(Some)
    }
}

/// The node after each round.
pub(crate) struct Next(pub(crate) Arc<Loop>);

impl Next {
    /// Decides which way is next.
    pub(crate) fn run(&self, call: &mut Call) -> Result<Option<Step>> {
        let place = call.state.loop_place(&self.0.id);
        let place = place.filter(|_| call.step != Step::Break);
        let read = place.and_then(|place| {
            let at = place.get("index")?.as_number()?.as_i64()?;
            let items = place.get("items")?.as_table()?.to_vec();
            Some((usize::try_from(at).ok()?.checked_add(1)?, items))
        });
        // Without a place there is no loop that could go on.
        let (at, items) = read.unwrap_or_default();
        self.0.go_to(&mut call.state, at, items).map(Some)
    }
}
