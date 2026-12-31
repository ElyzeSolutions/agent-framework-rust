//! Tests of the .NET project `Microsoft.Agents.AI.Valkey.UnitTests` for behavior that no Python test covers.
#![cfg(test)]

#[path = "../support/mod.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the support"
)]
mod support;
mod valkey_chat_history_provider_tests;
