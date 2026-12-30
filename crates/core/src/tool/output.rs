//! Turns the value of a tool into contents.

use agent_framework_types::{Content, ToolOutput};
use serde::Serialize;
use serde_json::Value;

use super::ToolError;

/// A value that a tool can return.
///
/// A text is one text part as it is. Contents stay as they are. Wrap another value in [`Json`]: it becomes a text with its JSON.
pub trait IntoToolOutput {
    /// Converts the value.
    ///
    /// # Errors
    ///
    /// The value is an error, or it has no JSON form.
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError>;
}

/// Gives the model a value as JSON text.
#[derive(Debug, Clone, Copy)]
pub struct Json<T>(pub T);

impl<T: Serialize> IntoToolOutput for Json<T> {
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
        Ok(vec![Content::text(serde_json::to_string(&self.0)?)])
    }
}

macro_rules! output {
    ($($value:ty: $name:ident => $contents:expr;)*) => {
        $(impl IntoToolOutput for $value {
            fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
                let $name = self;
                Ok($contents)
            }
        })*
    };
}

output! {
    Vec<Content>: contents => contents;
    Content: content => vec![content];
    String: text => vec![Content::text(text)];
    &str: text => vec![Content::text(text)];
    (): _nothing => vec![Content::text("")];
    Value: value => ToolOutput::from(value).into_contents();
    ToolOutput: output => output.into_contents();
}

impl<T: IntoToolOutput, E: Into<ToolError>> IntoToolOutput for Result<T, E> {
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
        self.map_err(Into::into)?.into_tool_output()
    }
}
