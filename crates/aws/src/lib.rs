//! What the clients of Amazon Web Services need beside HTTP.
//!
//! - [`SigningTransport`] signs each request with Signature Version 4 and sends it with another transport.
//! - [`CredentialSource`] gives the keys. [`EnvironmentCredentials`] reads them from the usual variables, and a [`Profile`]
//!   has them in a file.
//! - [`FrameReader`] cuts the binary event stream of a service into [`Frame`]s.
//!
//! The official crates for signing and event streams bring 22 more packages with them. This crate needs only the hash functions that
//! the workspace uses anyway.

mod credentials;
mod frame;
mod frame_reader;
mod profile;
mod sign;
mod transport;

pub use agent_framework_transport::CredentialError;
pub use credentials::{
    CredentialSource, Credentials, EnvironmentCredentials, UsualCredentials, credentials_from,
};
pub use frame::{BrokenFrame, Failure, Frame};
pub use frame_reader::FrameReader;
pub use profile::Profile;
pub use transport::{Login, SigningTransport};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
