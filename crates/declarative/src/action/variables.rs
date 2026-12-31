//! The actions that set variables.

use agent_framework_core::types::Result;

use super::Work;
use super::fields::Fields;
use super::term::{Prose, Term};
use crate::value::Value;

/// `SetVariable` and `SetValue`: evaluates `value` and keeps it.
pub(super) fn set(fields: Fields<'_>, names: &[&'static str]) -> Result<Work> {
    let path = fields.target(names)?;
    let value = fields.term_or_blank("value");
    Ok(Box::new(move |call| {
        let value = value.value(&call.state)?;
        call.state.set(&path, value)
    }))
}

/// `SetTextVariable`: keeps the value as a text. `text` is a formula or a fixed text, `value` can also have `{Local.name}` in it.
pub(super) fn set_text(fields: Fields<'_>) -> Result<Work> {
    let path = fields.target(&["variable", "path"])?;
    let text = match fields.term("text") {
        Some(term) => Prose::Term(term),
        None => match fields.prose(&["value"]) {
            Some(text) => text,
            None => Prose::Template(String::new()),
        },
    };
    Ok(Box::new(move |call| {
        let text = text.text(&call.state)?;
        call.state.set(&path, text)
    }))
}

/// `SetMultipleVariables`: one after the other, so a later value can use an earlier one.
pub(super) fn set_all(fields: Fields<'_>) -> Result<Work> {
    let assignments = match fields.first(&["assignments", "variables"]) {
        None => &[],
        Some((_, Value::Table(rows))) => rows.as_slice(),
        Some((name, _)) => return Err(fields.error(format!("the field '{name}' must be a list"))),
    };
    let mut all: Vec<(String, Term)> = Vec::with_capacity(assignments.len());
    for assignment in assignments {
        let Some(record) = assignment.as_record() else {
            return Err(fields.error("each assignment must be a map"));
        };
        let assignment = Fields { record, ..fields };
        let path = assignment.target(&["variable", "path"])?;
        all.push((path, assignment.term_or_blank("value")));
    }
    Ok(Box::new(move |call| {
        for (path, value) in &all {
            let value = value.value(&call.state)?;
            call.state.set(path, value)?;
        }
        Ok(())
    }))
}

/// `ResetVariable`: the variable is blank again.
pub(super) fn reset(fields: Fields<'_>) -> Result<Work> {
    let path = fields.target(&["variable", "path"])?;
    Ok(Box::new(move |call| call.state.set(&path, Value::Blank)))
}

/// `ClearAllVariables`: forgets the variables of the author.
///
/// `variables` is `ConversationScopedVariables` for `Local`, which is the default, or `AllGlobalVariables` for `Global`. The other scopes of
/// this field do not exist in a workflow.
pub(super) fn clear(fields: Fields<'_>) -> Work {
    let scope = fields.term("variables");
    Box::new(move |call| {
        let scope = match &scope {
            Some(scope) => scope.text(&call.state)?,
            None => String::new(),
        };
        if scope.is_empty() || scope.eq_ignore_ascii_case("ConversationScopedVariables") {
            return call.state.clear_local();
        }
        if scope.eq_ignore_ascii_case("AllGlobalVariables") {
            return call.state.clear_global();
        }
        tracing::warn!(
            "ClearAllVariables does nothing for this scope: a workflow has only ConversationScopedVariables and AllGlobalVariables"
        );
        Ok(())
    })
}
