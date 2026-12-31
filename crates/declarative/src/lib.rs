//! Agents and workflows from YAML for Agent Framework.
//!
//! A definition is input from outside. It names a client, a tool or a value, and the program decides what stands behind the name. So a
//! definition never starts a program, never reads a file, and never sees a variable of the environment that the program did not allow.

mod formula;
mod value;
mod yaml;

pub use formula::{Formula, FormulaError, FormulaErrorKind};
pub use value::{Number, Record, Value};
pub use yaml::from_yaml;
