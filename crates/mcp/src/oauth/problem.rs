//! Why a sign-in did not work.

use agent_framework_core::types::{Error, ErrorKind};

/// Why a sign-in did not work. It is the source of the error, and its name is in the log. It has no text of a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum SignInProblem {
    /// The function for the person of a run gave nobody.
    #[error("the run does not say who the person is")]
    NoPerson,
    /// A server of the sign-in cannot be reached.
    #[error("a server of the sign-in cannot be reached")]
    NotReachable,
    /// A server of the sign-in has a failure of its own, or too much work.
    #[error("a server of the sign-in cannot answer now")]
    Unavailable,
    /// The metadata of the MCP server is for another server.
    #[error("the metadata of the MCP server is for another server")]
    WrongResource,
    /// The program does not trust the authorization server of the MCP server.
    #[error("the program does not trust the authorization server of the MCP server")]
    UntrustedIssuer,
    /// The authorization server has no metadata.
    #[error("the authorization server has no metadata")]
    NoMetadata,
    /// The metadata names another authorization server.
    #[error("the metadata names another authorization server")]
    WrongIssuer,
    /// An address of the authorization server is missing or not safe: it is not `https`, or it is in the network of this program.
    #[error("an address of the authorization server is missing or not safe")]
    UnsafeAddress,
    /// The authorization server does not say that it takes the proof of the code (PKCE with `S256`).
    #[error("the authorization server does not take PKCE with S256")]
    NoPkce,
    /// The authorization server knows this program in none of the ways that the program allows.
    #[error("the authorization server does not know this program, and the program cannot register")]
    NoRegistration,
    /// The authorization server did not register this program, or in a way that the program cannot use.
    #[error("the authorization server did not register this program")]
    RegistrationRefused,
    /// The browser came back with something that does not belong to this sign-in.
    #[error("the answer in the browser does not belong to this sign-in")]
    WrongReturn,
    /// The authorization server ended the sign-in with an error.
    #[error("the authorization server refused the sign-in")]
    Refused,
    /// The authorization server does not know this program any more.
    #[error("the authorization server does not know this program any more")]
    UnknownClient,
    /// The authorization server gave no token for the code, or none for the refresh token.
    #[error("the authorization server gave no token")]
    NoToken,
    /// The answer with the token cannot be used.
    #[error("the answer of the authorization server has no token that this program can use")]
    WrongToken,
    /// The store gave a text that is not of this version of the program.
    #[error("the store gave something that is not a sign-in")]
    WrongRecord,
}

/// The end of a sign-in without a token.
pub(super) enum Stop {
    Problem(SignInProblem),
    /// The browser or the store of the program failed.
    Program(Error),
}

impl From<SignInProblem> for Stop {
    fn from(problem: SignInProblem) -> Self {
        Self::Problem(problem)
    }
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Program(error)
    }
}

impl Stop {
    /// The error for the program. The log gets only the name of the problem.
    pub(super) fn into_error(self, server: &str) -> Error {
        match self {
            Self::Problem(problem) => {
                // Safe in a log: `problem` is one of the names of this crate, and `server` is only the host.
                tracing::warn!(server, ?problem, "a sign-in at an MCP server failed");
                let kind = match problem {
                    SignInProblem::NotReachable | SignInProblem::Unavailable => {
                        ErrorKind::Integration
                    }
                    _ => ErrorKind::IntegrationInvalidAuth,
                };
                let text = format!("The sign-in at the MCP server failed: {problem}.");
                Error::new(kind, text).with_source(problem)
            }
            Self::Program(error) => error,
        }
    }
}
