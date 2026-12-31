//! What the clients of Amazon Web Services need beside HTTP.
//!
//! - [`SigningTransport`] signs each request with Signature Version 4 and sends it with another transport.
//! - [`CredentialSource`] gives the keys. [`EnvironmentCredentials`] reads them from the usual variables.
//! - [`FrameReader`] cuts the binary event stream of a service into [`Frame`]s.
//!
//! The official crates for signing and event streams bring 22 more packages with them. This crate needs only the hash functions that
//! the workspace uses anyway.

mod credentials;
mod date;
mod frame;
mod frame_reader;
mod sign;
mod transport;

pub use agent_framework_transport::CredentialError;
pub use credentials::{CredentialSource, Credentials, EnvironmentCredentials};
pub use frame::{BrokenFrame, Failure, Frame};
pub use frame_reader::FrameReader;
pub use transport::{Login, SigningTransport};
