//! Tests of behavior that the Python package and the .NET package do not have.
#![cfg(test)]

#[cfg(unix)]
mod containers;
#[cfg(unix)]
#[path = "../tools/docker.rs"]
mod docker;
#[cfg(unix)]
#[path = "../tools/processes.rs"]
mod processes;
#[cfg(unix)]
mod sessions;
#[cfg(unix)]
mod trees;
