//! Sign in to Azure from Agent Framework for Rust.
//!
//! An [`AzureCredential`] gives the tokens for each client that takes a
//! [`TokenCredential`](agent_framework_transport::TokenCredential): Azure `OpenAI`, Foundry, Cosmos DB, storage and others. Behind it is
//! `azure_identity`, the official library of Microsoft. This crate adds the chain, the variables, the choice of a tenant, and a store for
//! the tokens.
//!
//! ```no_run
//! use agent_framework_azure_identity::AzureCredential;
//!
//! # fn example() -> agent_framework_core::types::Result<()> {
//! // On your computer: who signed in with `az login`.
//! let mine = AzureCredential::cli();
//! // The same program on your computer and in Azure.
//! let everywhere = AzureCredential::default_chain()?;
//! # Ok(())
//! # }
//! ```
//!
//! A token stays in memory until five minutes before its end. Many requests at the same time ask for it one time. No error, no log line
//! and no `Debug` shows a token or a secret.

mod chain;
mod credential;
mod failure;
mod process;
mod source;

#[cfg(test)]
mod tests;

pub use credential::AzureCredential;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
