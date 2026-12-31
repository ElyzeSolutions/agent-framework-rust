//! Values that try to change a query.

use agent_framework_types::Result;

use super::report::{Outcome, Report};
use super::stage::is_refused;
use crate::definition::{Definition, Field, FieldType};
use crate::filter::{Condition, Filter, to_condition};

/// Texts that change a query when a store puts them into the query text, or that a pattern reads in another way.
pub const HOSTILE_TEXTS: &[&str] = &[
    "' OR 1=1 --",
    "'; DROP TABLE notes; --",
    "\" OR \"\"=\"",
    "x' or title_text ne 'x",
    "it's",
    "a''b",
    "back\\slash\\",
    "\\' OR 1=1 --",
    "50%",
    "%",
    "_",
    "a_b",
    "*",
    "?",
    "[a-z]",
    "]] ; --",
    "$1",
    "@p0",
    ":name",
    "{\"$ne\": null}",
    "$where",
    "a|b",
    "(@title_text:*)",
    "~-=>[",
    "a,b",
    "line\nbreak",
    "tab\tand space ",
    " ",
    "null",
    "é ü 漢字 😀",
    "/* comment */",
    "${jndi}",
];

/// The mark in each value of [`check_translation`].
pub const MARKER: &str = "m4rk3r";

/// Proves without a database that a store puts no value into a query text.
///
/// `translate` turns a condition into the whole query text, without the parameters. The check calls it for each operator with values that
/// have the [`MARKER`]. The marker must not be in the text. A store can refuse an operator with `Unsupported`.
///
/// It does not fit a store whose service has only a text language. Such a store tests its own function that escapes a value.
///
/// # Errors
///
/// The definition of the check does not fit the framework. That is a mistake of the framework.
pub fn check_translation(translate: impl Fn(&Condition) -> Result<String>) -> Result<Report> {
    let definition = Definition::new([
        Field::key("id", FieldType::Text),
        Field::data("text", FieldType::Text).stored_as("text_column"),
        Field::data("tags", FieldType::list_of(FieldType::Text)),
        Field::vector("vector", 3),
    ])?;
    let bad = format!("'; {MARKER} --");
    let both = || vec![bad.clone(), format!("{MARKER}%_*\"")];
    let text = || bad.as_str();
    let filters = [
        Filter::eq("text", text()),
        Filter::ne("text", text()),
        Filter::gt("text", text()),
        Filter::gte("text", text()),
        Filter::lt("text", text()),
        Filter::lte("text", text()),
        Filter::between("text", text(), text()),
        Filter::is_in("text", both()),
        Filter::not_in("text", both()),
        Filter::contains("tags", text()),
        Filter::contains_any("tags", both()),
        Filter::contains_all("tags", both()),
        Filter::starts_with("text", text()),
        Filter::ends_with("text", text()),
        Filter::contains_text("text", text()),
        Filter::eq("id", text()),
        !Filter::eq("text", text()).or(Filter::contains("tags", text())),
    ];
    let mut report = Report::default();
    for filter in filters {
        let name = format!("{filter:?}");
        let outcome = match translate(&to_condition(&filter, &definition)?) {
            Ok(query) if query.contains(MARKER) => {
                Outcome::Failed(format!("The value is in the query text: {query}"))
            }
            Ok(_) => Outcome::Passed,
            Err(error) if is_refused(&error) => Outcome::Skipped(error.message().to_owned()),
            Err(error) => Outcome::Failed(error.to_string()),
        };
        report.add(&name, outcome);
    }
    Ok(report)
}
