//! Tools that work on files.
//!
//! The files are in a [`FileStore`](crate::files::FileStore). Sessions share them, unless the provider is
//! [`session_scoped`](FileAccessProvider::session_scoped). A person approves each call: the program can switch that off for the tools
//! that read, for the ones that write, or for both.

mod provider;
mod schemas;
mod texts;
mod workspace;

pub use provider::FileAccessProvider;
