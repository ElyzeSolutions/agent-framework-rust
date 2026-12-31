//! Tests of the .NET project `Microsoft.Agents.AI.Hosting.AzureStorage.UnitTests`.
#![cfg(test)]

mod azure_blob_agent_host_builder_extensions_tests;
mod azure_blob_agent_session_store_key_tests;
mod azure_blob_agent_session_store_tests;
#[path = "../support/mod.rs"]
#[expect(dead_code, reason = "each test program uses another part of the fake")]
mod support;
