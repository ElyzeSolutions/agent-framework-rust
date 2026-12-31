//! Tests that Microsoft does not have.
#![cfg(test)]

mod approvals;
#[path = "../foundry_hosting/flows.rs"]
#[expect(dead_code, reason = "The tests of the Python names use the rest.")]
mod flows;
#[path = "../foundry_hosting/recorder.rs"]
#[expect(dead_code, reason = "The tests of the Python names use the rest.")]
mod recorder;
mod remembering;
#[path = "../foundry_hosting/request.rs"]
#[expect(dead_code, reason = "The tests of the Python names use the rest.")]
mod request;
mod requests;
mod restore;
mod server;
mod stores;
mod uris;
mod workflows;
