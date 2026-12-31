//! `SendActivity`: a text for the reader of the workflow.

use agent_framework_core::types::Result;

use super::Work;
use super::fields::Fields;

/// Yields the text. An empty text yields nothing.
pub(super) fn send(fields: Fields<'_>) -> Result<Work> {
    let text = fields.prose(&["activity"])?;
    Ok(Box::new(move |call| {
        let Some(text) = &text else {
            return Ok(());
        };
        let text = text.text(&call.state)?;
        if !text.is_empty() {
            call.ctx.output(text);
        }
        Ok(())
    }))
}
