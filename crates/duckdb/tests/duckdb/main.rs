//! The tests of the Python package `agent-framework-duckdb`.
//!
//! The tests that need a database run with the feature `driver` and the library of `DuckDB`.
#![cfg(test)]

mod conftest;
mod test_collection;
mod test_settings;
