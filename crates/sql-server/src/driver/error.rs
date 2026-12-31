//! Errors without values.

use std::fmt;

use agent_framework_sql::driver_error;
use agent_framework_types::{Error, ServiceFacts};
use tiberius::{ColumnData, Row};

/// The numbers of the errors whose texts have names and limits, but never a value of a record.
const SAFE: [u32; 21] = [
    102, 207, 208, 229, 262, 1088, 1205, 1222, 1750, 1801, 1919, 2705, 2714, 2715, 2760, 3701,
    3930, 4060, 8623, 8632, 42204,
];
/// The name of the first column of the row that says that a statement failed.
const MARK: &str = "agent_framework_error";

/// An error that the server gave.
///
/// The server puts the values of a record into some of its texts, for example the key that is there twice. This type has only what is safe
/// in a log. [`agent_framework_types::Error`] has it as its source.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServerError {
    /// The number, for example 2627 for a key that is there already.
    pub number: u32,
    /// The state. It says more about some of the numbers, for example 18456 for a sign-in that failed.
    pub state: u8,
    /// The text of the server, when it cannot have a value in it.
    pub message: Option<String>,
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            number,
            state,
            message,
        } = self;
        write!(
            f,
            "The server gave the error {number} with the state {state}"
        )?;
        match message {
            Some(message) => write!(f, ": {message}"),
            None => f.write_str("."),
        }
    }
}

impl std::error::Error for ServerError {}

fn error_of(number: u32, state: u8, message: &str) -> Error {
    let message = SAFE.contains(&number).then(|| message.to_owned());
    let error = ServerError {
        number,
        state,
        message,
    };
    let facts = ServiceFacts::default().with_code(Some(&number.to_string()));
    driver_error("SQL Server", error).with_detail(facts)
}

/// The error for a caller.
pub(super) fn failed(error: tiberius::error::Error) -> Error {
    match error {
        tiberius::error::Error::Server(error) => {
            error_of(error.code(), error.state(), error.message())
        }
        error => driver_error("SQL Server", error),
    }
}

/// Catches the errors of a statement on the server.
///
/// The driver writes the text of each error that it gets into the log, also when it quotes a record. So the server sends a row in its place.
#[derive(Default)]
pub(super) struct Guard(Option<Error>);

impl Guard {
    pub(super) fn around(text: &str) -> String {
        let safe = SAFE.map(|number| number.to_string()).join(", ");
        format!(
            "BEGIN TRY {text}; END TRY BEGIN CATCH SELECT ERROR_NUMBER() AS [{MARK}], ERROR_STATE() AS [state], \
             CASE WHEN ERROR_NUMBER() IN ({safe}) THEN ERROR_MESSAGE() ELSE N'' END AS [message]; END CATCH"
        )
    }

    /// True when the row is an error, and no row of the statement.
    pub(super) fn takes(&mut self, row: &Row) -> bool {
        if row.columns().first().map(tiberius::Column::name) != Some(MARK) {
            return false;
        }
        let mut cells = row.cells().map(|(_, value)| value);
        let mut number = || match cells.next() {
            Some(ColumnData::I32(Some(number))) => u32::try_from(*number).unwrap_or(0),
            _ => 0,
        };
        let (code, state) = (number(), number());
        let message = match cells.next() {
            Some(ColumnData::String(Some(text))) => text.as_ref(),
            _ => "",
        };
        let error = error_of(code, u8::try_from(state).unwrap_or(0), message);
        self.0.get_or_insert(error);
        true
    }

    pub(super) fn error(&mut self) -> Option<Error> {
        self.0.take()
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use tiberius::ColumnType;

    use super::*;

    fn caught(number: i32, message: &str) -> Option<Error> {
        let row = Row::builder()
            .column(MARK, ColumnType::Int4, ColumnData::I32(Some(number)))
            .column("state", ColumnType::Int4, ColumnData::I32(Some(3)))
            .column(
                "message",
                ColumnType::NVarchar,
                ColumnData::String(Some(message.to_owned().into())),
            )
            .build();
        let mut guard = Guard::default();
        assert!(guard.takes(&row));
        guard.error()
    }

    #[test]
    fn a_text_with_a_value_does_not_get_out() {
        let error = caught(2627, "The duplicate key value is (private-test-value).").unwrap();
        assert!(!format!("{error:?}").contains("private-test-value"));
        let source = error
            .source()
            .unwrap()
            .downcast_ref::<ServerError>()
            .unwrap();
        assert_eq!((source.number, source.state), (2627, 3));
        assert_eq!(source.message, None);
        let error = caught(208, "Invalid object name 'dbo.x'.").unwrap();
        assert!(error.source().unwrap().to_string().ends_with("'dbo.x'."));
    }

    #[test]
    fn a_row_of_the_statement_is_no_error() {
        let row = Row::builder()
            .column("id", ColumnType::Int4, ColumnData::I32(Some(1)))
            .build();
        let mut guard = Guard::default();
        assert!(!guard.takes(&row));
        assert!(guard.error().is_none());
    }
}
