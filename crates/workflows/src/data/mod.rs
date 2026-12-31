//! What travels between executors.

mod kind;
mod set;
mod types;
mod value;

use serde::Serialize;
use serde::de::DeserializeOwned;

pub use kind::DataType;
pub use set::{Any, At, Carries, DataTypes, Open};
pub use value::DataValue;

/// A type that executors can send, yield, ask for and answer.
///
/// It needs a name and a JSON form, no macro of this crate:
///
/// ```
/// use agent_framework_workflows::{DataType, WorkflowData};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Serialize, Deserialize)]
/// struct Order {
///     amount: u32,
/// }
///
/// impl WorkflowData for Order {
///     fn data_type() -> DataType {
///         DataType::named("order")
///     }
/// }
/// ```
///
/// An enum for several types names all of them with [`DataType::OneOf`]. A type for a few allowed texts uses the name `string`: a
/// handler for it takes only texts that it can read.
pub trait WorkflowData: Serialize + DeserializeOwned + Clone + Send + Sync + 'static {
    /// The descriptor of the type.
    fn data_type() -> DataType;

    /// Reads a value. The default is right for almost each type.
    #[must_use]
    fn from_value(value: &DataValue) -> Option<Self> {
        value.read()
    }

    /// Holds a value. The default is right for almost each type.
    #[must_use]
    fn into_value(self) -> DataValue {
        DataValue::hold(self)
    }
}
