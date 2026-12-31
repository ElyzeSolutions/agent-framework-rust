//! Turns the value of a tool into contents.

use agent_framework_types::{
    Content, Letters, ToolOutput, spaced_json, without_additional_properties,
};
use serde::Serialize;
use serde_json::Value;

use super::ToolError;
use super::json::write_json;

/// A value that a tool can return.
///
/// - A text is one text part as it is, without quotes. A number and a `bool` are their JSON text.
/// - Contents stay as they are, so an image stays an image. In a mixed [`ToolOutput::List`] each other item becomes a text part.
/// - Nothing, `()` or `None`, is one empty text.
/// - Wrap another value in [`Json`]: it becomes one text with its JSON.
pub trait IntoToolOutput: Sized {
    /// Converts the value into what the model sees.
    ///
    /// # Errors
    ///
    /// The value is an error.
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError>;

    /// Converts the value into plain JSON, for a program that calls the tool itself. See [`Tool::invoke_raw`](super::Tool::invoke_raw).
    ///
    /// Without its own version it is the text of a single text part, and else a list of the contents.
    ///
    /// # Errors
    ///
    /// The value is an error, or it has no JSON form.
    fn into_value(self) -> Result<Value, ToolError> {
        self.into_tool_output()
            .map(|contents| contents_as_value(&contents))
    }

    /// Converts the answer of a parser, see [`Tool::with_result_parser`](super::Tool::with_result_parser). It is
    /// [`Self::into_tool_output`], but an empty list of contents stays empty: the parser says that the model gets nothing.
    ///
    /// # Errors
    ///
    /// The value is an error.
    fn into_parsed_output(self) -> Result<Vec<Content>, ToolError> {
        self.into_tool_output()
    }
}

/// Contents as JSON: a single text is this text, everything else is a list.
pub(super) fn contents_as_value(contents: &[Content]) -> Value {
    if let [content] = contents
        && let Some(text) = content.as_text()
    {
        return Value::from(text);
    }
    contents.iter().map(visible_json).collect()
}

/// A content as JSON without the data of the program.
pub(super) fn visible_json(content: &Content) -> Value {
    without_additional_properties(|| Value::Object(content.to_json()))
}

/// Gives the model a value as JSON text. The text is the one that the Python version writes, and the fields keep their order.
///
/// A value that is only a text has no quotes. When the value has no JSON form, the model gets a text that says so and names only the
/// type.
///
/// Return a [`Content`] without this wrapper: in JSON, an image is only a long text. The data of the program in a content is not in the
/// JSON.
#[derive(Debug, Clone, Copy)]
pub struct Json<T>(pub T);

impl<T: Serialize> IntoToolOutput for Json<T> {
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
        let text = match without_additional_properties(|| write_json(&self.0)) {
            Ok(json) if json == "null" => String::new(),
            Ok(json) if json.starts_with('"') => serde_json::from_str(&json)?,
            Ok(json) => json,
            Err(error) => {
                let name = short_name(std::any::type_name::<T>());
                let category = error.classify();
                tracing::warn!(
                    r#type = name,
                    ?category,
                    "the result of a tool has no JSON form"
                );
                format!("[{name} could not be serialized as JSON]")
            }
        };
        Ok(vec![Content::text(text)])
    }

    fn into_value(self) -> Result<Value, ToolError> {
        Ok(without_additional_properties(|| {
            serde_json::to_value(self.0)
        })?)
    }
}

/// The name of a type without its modules.
fn short_name(name: &str) -> String {
    let mut short = String::new();
    let mut start = 0;
    for letter in name.chars() {
        if letter == ':' {
            short.truncate(start);
            continue;
        }
        short.push(letter);
        if matches!(letter, '<' | '(' | '[' | '&' | ' ') {
            start = short.len();
        }
    }
    short
}

impl IntoToolOutput for ToolOutput {
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
        Ok(match self {
            Self::Content(content) => vec![*content],
            Self::Json(Value::Null) => vec![Content::text("")],
            Self::List(items) if items.iter().any(|item| matches!(item, Self::Content(_))) => {
                items.into_iter().map(into_content).collect()
            }
            other => vec![into_content(other)],
        })
    }

    fn into_value(self) -> Result<Value, ToolError> {
        Ok(as_value(self))
    }
}

fn into_content(output: ToolOutput) -> Content {
    match output {
        ToolOutput::Content(content) => *content,
        ToolOutput::Json(Value::String(text)) => Content::text(text),
        other => Content::text(spaced_json(&as_value(other), Letters::Ascii, false)),
    }
}

fn as_value(output: ToolOutput) -> Value {
    match output {
        ToolOutput::Content(content) => visible_json(&content),
        ToolOutput::List(items) => items.into_iter().map(as_value).collect(),
        ToolOutput::Json(value) => value,
    }
}

macro_rules! through_tool_output {
    ($($value:ty)*) => {
        $(impl IntoToolOutput for $value {
            fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
                ToolOutput::from(self).into_tool_output()
            }

            fn into_value(self) -> Result<Value, ToolError> {
                ToolOutput::from(self).into_value()
            }
        })*
    };
}

through_tool_output!(Content Value String &str);

impl IntoToolOutput for Vec<Content> {
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
        ToolOutput::from(self).into_tool_output()
    }

    fn into_value(self) -> Result<Value, ToolError> {
        ToolOutput::from(self).into_value()
    }

    fn into_parsed_output(self) -> Result<Vec<Content>, ToolError> {
        Ok(self)
    }
}

macro_rules! through_json {
    ($($value:ty)*) => {
        $(impl IntoToolOutput for $value {
            fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
                Json(self).into_tool_output()
            }

            fn into_value(self) -> Result<Value, ToolError> {
                Json(self).into_value()
            }
        })*
    };
}

through_json!(() bool i8 i16 i32 i64 isize u8 u16 u32 u64 usize);

macro_rules! floats {
    ($($value:ty)*) => {
        $(impl IntoToolOutput for $value {
            fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
                // JSON has no such numbers. As text, the names of Python say more than nothing.
                let name = match self {
                    <$value>::INFINITY => "Infinity",
                    <$value>::NEG_INFINITY => "-Infinity",
                    float if float.is_nan() => "NaN",
                    float => return Json(float).into_tool_output(),
                };
                Ok(vec![Content::text(name)])
            }

            fn into_value(self) -> Result<Value, ToolError> {
                Json(self).into_value()
            }
        })*
    };
}

floats!(f32 f64);

impl<T: IntoToolOutput> IntoToolOutput for Option<T> {
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
        self.map_or_else(|| ().into_tool_output(), T::into_tool_output)
    }

    fn into_value(self) -> Result<Value, ToolError> {
        self.map_or(Ok(Value::Null), T::into_value)
    }

    fn into_parsed_output(self) -> Result<Vec<Content>, ToolError> {
        self.map_or_else(|| ().into_tool_output(), T::into_parsed_output)
    }
}

impl<T: IntoToolOutput, E: Into<ToolError>> IntoToolOutput for Result<T, E> {
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
        self.map_err(Into::into)?.into_tool_output()
    }

    fn into_value(self) -> Result<Value, ToolError> {
        self.map_err(Into::into)?.into_value()
    }

    fn into_parsed_output(self) -> Result<Vec<Content>, ToolError> {
        self.map_err(Into::into)?.into_parsed_output()
    }
}
