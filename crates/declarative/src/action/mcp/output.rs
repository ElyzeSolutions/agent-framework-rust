//! Writes the result of an MCP tool into the state.

use agent_framework_core::types::{Content, ContentKind, Message, Result, Role};

use super::is_yes;
use crate::action::agent::add;
use crate::action::fields::Fields;
use crate::action::term::Term;
use crate::mcp::McpToolResult;
use crate::message;
use crate::value::Value;
use crate::workflow::Call;

/// Where the parts of a result go.
pub(super) struct Output {
    messages: Option<String>,
    result: Option<String>,
    /// True shows the result to the user. Without the field it does.
    auto_send: Option<Term>,
}

impl Output {
    /// Reads `output` with `result`, `messages` and `autoSend`.
    pub(super) fn read(fields: Fields<'_>) -> Result<Self> {
        let Some(output) = fields.inner("output") else {
            return Ok(Self {
                messages: None,
                result: None,
                auto_send: None,
            });
        };
        Ok(Self {
            messages: output.short_variable("messages")?,
            result: output.short_variable("result")?,
            auto_send: output.term("autoSend")?,
        })
    }

    pub(super) fn is_shown(&self, call: &Call) -> Result<bool> {
        match &self.auto_send {
            Some(term) => Ok(is_yes(&term.value(&call.state)?)),
            None => Ok(true),
        }
    }

    pub(super) fn keep_error(&self, call: &mut Call, error: &str) -> Result<()> {
        if let Some(path) = &self.result {
            call.state.set(path, format!("Error: {error}"))?;
        }
        Ok(())
    }

    pub(super) fn keep(
        &self,
        call: &mut Call,
        result: McpToolResult,
        is_shown: bool,
        conversation: Option<&str>,
    ) -> Result<()> {
        if let Some(error) = &result.error {
            let is_empty = error.is_empty();
            let error = if is_empty {
                "MCP tool invocation failed."
            } else {
                error
            };
            return self.keep_error(call, error);
        }
        let values: Vec<Value> = result.outputs.iter().map(value).collect::<Result<_>>()?;
        let shown = shown(&values);
        if let Some(path) = &self.result
            && !values.is_empty()
        {
            call.state.set(path, Value::Table(values))?;
        }
        if let Some(path) = &self.messages {
            let message = Message::new(Role::TOOL, result.outputs.clone());
            call.state.set(path, message::to_value(&message)?)?;
        }
        if let Some(shown) = shown.filter(|_| is_shown) {
            call.ctx.output(shown);
        }
        match conversation {
            Some(id) => add(
                call,
                Some(id),
                &Message::new(Role::ASSISTANT, result.outputs),
            ),
            None => Ok(()),
        }
    }
}

/// A part of the result: the JSON of a text, or the text, or the address of a file.
fn value(content: &Content) -> Result<Value> {
    Ok(match &content.kind {
        ContentKind::Text(text) => match serde_json::from_str::<serde_json::Value>(&text.text) {
            Ok(json) => json.into(),
            Err(_) => text.text.as_str().into(),
        },
        ContentKind::Data(media) | ContentKind::Uri(media) => media.uri.as_str().into(),
        _ => serde_json::to_value(content)?.into(),
    })
}

/// The text for the user: the lines of all texts, or JSON when a part is something else.
fn shown(values: &[Value]) -> Option<String> {
    let texts: Option<Vec<&str>> = values.iter().map(Value::as_text).collect();
    match (values, texts) {
        ([], _) => None,
        (_, Some(texts)) => Some(texts.join("\n")),
        ([one], None) => Some(one.to_json_text()),
        (all, None) => Some(Value::Table(all.to_vec()).to_json_text()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::shown;
    use crate::value::Value;

    #[test]
    fn the_text_for_the_user_has_lines_or_json() {
        for (values, text) in [
            (json!([]), None),
            (json!(["hello"]), Some("hello")),
            (json!(["a", "b"]), Some("a\nb")),
            (json!([42]), Some("42")),
            (json!([null]), Some("null")),
            (json!([{"k": "v"}]), Some(r#"{"k":"v"}"#)),
            (json!(["hello", 42]), Some(r#"["hello",42]"#)),
        ] {
            let values = Value::from(values);
            assert_eq!(shown(values.as_table().unwrap()).as_deref(), text);
        }
    }
}
