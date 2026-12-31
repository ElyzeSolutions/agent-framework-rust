//! The tests of the Python package `declarative`.
#![cfg(test)]

#[path = "../support/mod.rs"]
mod support;
mod test_declarative_loader;
mod test_declarative_models;
mod test_declarative_state_path_safety;
mod test_powerfx_functions;
mod test_powerfx_safe;
mod test_powerfx_yaml_compatibility;
mod test_workflow_state;
