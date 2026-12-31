//! Repairs arguments that a model wrote in its own form.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::ToolError;
use serde_json::Value;

type Parse = dyn Fn(Value) -> Result<Value, ToolError> + Send + Sync;

/// Turns what the model wrote into the arguments of a script. Use it for a model that sends the arguments as a text, for example.
///
/// It gets the raw value, also `null` for no arguments, and gives an object, or `null` for no arguments.
#[derive(Clone)]
pub struct ArgumentParser(Arc<Parse>);

impl ArgumentParser {
    /// A parser of a function. It runs one time for each call.
    pub fn new(parse: impl Fn(Value) -> Result<Value, ToolError> + Send + Sync + 'static) -> Self {
        Self(Arc::new(parse))
    }

    pub(super) fn parse(&self, arguments: Value) -> Result<Value, ToolError> {
        (self.0)(arguments)
    }
}

impl fmt::Debug for ArgumentParser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ArgumentParser")
    }
}
