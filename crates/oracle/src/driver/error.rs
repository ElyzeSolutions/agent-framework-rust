//! Errors without values.

use std::fmt;

use agent_framework_sql::driver_error;
use agent_framework_types::{Error, ServiceFacts};
use oracledb::ErrorKind;

/// The numbers of the errors whose texts have names and limits, but never a value of a record.
const SAFE: [u32; 34] = [
    54, 60, 900, 903, 904, 905, 906, 907, 922, 923, 933, 936, 942, 955, 972, 1000, 1013, 1017,
    1031, 1045, 1408, 1536, 1652, 1653, 1658, 1950, 2261, 12899, 28000, 28001, 30036, 51801, 51803,
    65096,
];

/// An error that the server or the driver gave.
///
/// The server puts the values of a record into some of its texts, and the driver the address. This type has only what is safe in a log.
/// [`agent_framework_types::Error`] has it as its source.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OracleError {
    /// The number of the server, for example 1 for a key that is there already. `None`: the error is from the driver.
    pub code: Option<u32>,
    /// What happened, when the text cannot have a value in it.
    pub message: Option<String>,
}

impl fmt::Display for OracleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.code, &self.message) {
            (Some(code), Some(message)) => {
                write!(f, "The server gave the error ORA-{code:05}: {message}")
            }
            (Some(code), None) => write!(f, "The server gave the error ORA-{code:05}."),
            (None, Some(message)) => f.write_str(message),
            (None, None) => f.write_str("The driver could not run the statement."),
        }
    }
}

impl std::error::Error for OracleError {}

impl OracleError {
    /// An error with this number of the server, for a program that opens the connections itself with another driver.
    #[must_use]
    pub fn new(code: u32) -> Self {
        Self {
            code: Some(code),
            message: None,
        }
    }

    fn of_server(code: usize, text: &str) -> Self {
        let code = u32::try_from(code).unwrap_or_default();
        // The later lines are other errors with their own numbers.
        let message = text.lines().next().unwrap_or_default();
        let start = format!("ORA-{code:05}: ");
        let message = message.strip_prefix(&start).unwrap_or(message);
        Self {
            code: Some(code),
            message: SAFE.contains(&code).then(|| message.to_owned()),
        }
    }
}

impl From<oracledb::Error> for OracleError {
    fn from(error: oracledb::Error) -> Self {
        let message = match error.kind() {
            ErrorKind::DbError(error) => {
                return Self::of_server(error.code(), &error.to_string());
            }
            ErrorKind::ListenerRefusedConnection(.., code) => {
                return Self::of_server(*code, "");
            }
            ErrorKind::CallTimeoutExceeded => "The server was silent for too long.",
            ErrorKind::DeadConnection
            | ErrorKind::NotConnected
            | ErrorKind::StreamOperation
            | ErrorKind::UnableToRecover => "There is no connection to the server, or it is lost.",
            ErrorKind::NoConnectString => {
                "There is no address. Set `dsn` or the variable ORACLE_DSN."
            }
            ErrorKind::NoCredentials => "There is no user with a password, and no token.",
            ErrorKind::InvalidConnectString(..)
            | ErrorKind::InvalidDescriptorNode(..)
            | ErrorKind::InvalidNetworkName(_) => "The address has a mistake.",
            ErrorKind::InvalidServiceName(..) | ErrorKind::InvalidSid(..) => {
                "The server does not know the service of the address."
            }
            ErrorKind::NoConfigDir | ErrorKind::TnsAliasNotFound(..) => {
                "The address is a name that is not in a file `tnsnames.ora`."
            }
            ErrorKind::AuthRequiresTcps => "A token needs an address with `tcps://`.",
            ErrorKind::TlsOperation => "The connection with TLS failed.",
            ErrorKind::PemFileOperation
            | ErrorKind::PrivateKeyInvalid(_)
            | ErrorKind::WalletPasswordMissingOrInvalid(..)
            | ErrorKind::WalletPrivateKeyInvalid(_)
            | ErrorKind::WalletUnreadable(_) => "The wallet or its password is wrong.",
            ErrorKind::ServerVersionNotSupported => "The server is too old for the driver.",
            // Some of the others quote a value or a statement.
            _ => {
                return Self {
                    code: None,
                    message: None,
                };
            }
        };
        Self {
            code: None,
            message: Some(message.to_owned()),
        }
    }
}

/// The error for a caller.
pub(super) fn failed(error: oracledb::Error) -> Error {
    let error = OracleError::from(error);
    let code = error.code.map(|code| format!("ORA-{code:05}"));
    let facts = ServiceFacts::default().with_code(code.as_deref());
    driver_error("Oracle", error).with_detail(facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_with_a_value_does_not_get_out() {
        let text = "ORA-00001: unique constraint (A.B) violated on table A.NOTES columns (ID)\n\
                    ORA-03301: (ORA-00001 details) row with column values (ID:'secret') already exists";
        let error = OracleError::of_server(1, text);
        assert_eq!(error.code, Some(1));
        assert!(!format!("{error} {error:?}").contains("secret"));
        let text = "ORA-00942: table or view \"A\".\"NOTES\" does not exist\nHelp: secret";
        let error = OracleError::of_server(942, text);
        let shown =
            "The server gave the error ORA-00942: table or view \"A\".\"NOTES\" does not exist";
        assert_eq!(error.to_string(), shown);
    }

    #[test]
    fn a_wrong_address_does_not_get_out() {
        let config = oracledb::Config::default();
        let error = config.set_connect_string("(DESCRIPTION=(SECRET=private-test-value)");
        let error = OracleError::from(error.err().unwrap());
        assert!(!format!("{error} {error:?}").contains("private-test-value"));
    }
}
