//! The tests of the .NET project `Microsoft.Agents.AI.Mem0.UnitTests`.
#![cfg(test)]

mod feature_usage_activation_tests;
mod mem0_client_tests;
mod mem0_provider_tests;
#[path = "../support/mod.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the helpers"
)]
mod support;
