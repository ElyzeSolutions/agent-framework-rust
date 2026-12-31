//! `test_mcp_http_auth.py`: many persons use one server object, each with their own headers.
//!
//! Python has one connection and changes it when another person comes. Here each person has a connection, so nobody waits for the
//! work of somebody else. The tests prove the same for a person: the own headers, the own session, the own list of tools.

mod calls;
mod failures;
mod lifetime;
mod persons;
mod recovery;
pub mod support;
