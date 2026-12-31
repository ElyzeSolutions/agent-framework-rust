//! Tests of behavior that the Python package and the .NET package do not have.
#![cfg(test)]

#[cfg(unix)]
#[path = "../dotnet/code.rs"]
mod code;
#[cfg(unix)]
mod code_runs;
#[cfg(unix)]
mod containers;
#[cfg(unix)]
#[path = "../tools/docker.rs"]
mod docker;
#[path = "../tools/host.rs"]
mod host;
#[cfg(unix)]
mod memory_ids;
mod mounts;
#[cfg(unix)]
#[path = "../tools/processes.rs"]
mod processes;
#[cfg(unix)]
mod sessions;
#[cfg(unix)]
mod trees;
#[cfg(unix)]
mod trust;
