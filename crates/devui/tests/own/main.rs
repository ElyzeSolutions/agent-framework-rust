//! What the tests of Python and .NET do not check: foreign input, stops, and limits.
#![cfg(test)]

mod agents;
#[path = "../common/azure.rs"]
mod azure;
mod callers;
mod cloud;
mod folders;
mod front;
mod runs;
#[path = "../common/site.rs"]
mod site;
mod traces;
mod workflows;
