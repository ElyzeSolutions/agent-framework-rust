//! `packages/a2a/tests/test_a2a_agent.py`.
//!
//! Python has one client for each kind of answer. Here one client has both calls. A whole answer is always one item, so the tests in
//! which a whole answer has several items follow a task: that is the way in which several items can come.

mod artifacts;
mod background;
mod connect;
mod contents;
mod forwarded;
mod input_required;
mod metadata;
mod progress;
mod providers;
mod run;
mod session;
