//! The tests of the .NET project `Microsoft.Agents.AI.Purview.UnitTests` that Python does not have.
#![cfg(test)]

#[expect(dead_code, reason = "The other test programs use more of it.")]
#[path = "../support/mod.rs"]
mod support;

mod channel_handler_tests;
mod feature_usage_activation_tests;
mod purview_client_tests;
mod purview_extensions_tests;
mod purview_wrapper_tests;
mod scoped_content_processor_tests;
