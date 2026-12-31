//! Rules of compaction that the tests of Python do not check.
#![cfg(test)]

#[path = "../support/client.rs"]
mod client;
#[path = "../support/logs.rs"]
mod logs;

mod approvals;
mod chance;
mod conditions;
mod context;
mod failures;
mod groups;
mod long;
mod odd;
mod pairs;
mod pinned;
mod prepared;
mod provider;
mod reference;
mod request;
mod run;
mod stored;
mod strategies;
mod summaries;
mod talk;
