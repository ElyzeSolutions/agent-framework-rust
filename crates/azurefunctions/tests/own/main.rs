//! Tests of this version that Python and .NET do not have.
#![cfg(test)]

#[path = "../azurefunctions/host.rs"]
#[expect(dead_code, reason = "the tests of Python use the rest")]
mod host;

mod files;
mod owner;
mod real_host;
mod recorded;
mod requests;
mod routes;
mod run;
mod server;
mod triggers;
