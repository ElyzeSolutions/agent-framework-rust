//! Tests of behavior that the Python package and the .NET package do not have.
#![cfg(test)]

#[path = "../tools/processes.rs"]
mod processes;
#[cfg(unix)]
mod sessions;
#[cfg(unix)]
mod trees;
