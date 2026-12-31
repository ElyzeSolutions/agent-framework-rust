//! What the function of a workflow can return.

use crate::{DataValue, WorkflowData};

/// What the function of a workflow can return: a value that becomes the output of the workflow, or `()` for no output.
pub trait FunctionOutput: Send + 'static {
    /// The output, if there is one.
    fn into_output(self) -> Option<DataValue>;
}

impl FunctionOutput for () {
    fn into_output(self) -> Option<DataValue> {
        None
    }
}

impl<T: WorkflowData> FunctionOutput for T {
    fn into_output(self) -> Option<DataValue> {
        let value = self.into_value();
        // `None` is no output.
        let empty = value.to_json().is_ok_and(|json| json.is_null());
        (!empty).then_some(value)
    }
}
