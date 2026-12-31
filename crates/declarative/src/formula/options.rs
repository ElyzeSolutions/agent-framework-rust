//! The fixed names that some functions take: `TimeUnit.Days`.

use super::error::code;
use crate::value::Value;

/// The units of `DateAdd` and `DateDiff`.
pub(super) const UNITS: &[&str] = &[
    "Milliseconds",
    "Seconds",
    "Minutes",
    "Hours",
    "Days",
    "Months",
    "Quarters",
    "Years",
];

/// The first day of a week. `MondayZero` counts from zero.
pub(super) const WEEK_STARTS: &[&str] = &[
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "MondayZero",
];

/// The ready formats of `Text`.
pub(super) const DATE_FORMATS: &[&str] = &[
    "UTC",
    "ShortDate",
    "LongDate",
    "ShortTime",
    "LongTime",
    "ShortTime24",
    "LongTime24",
    "ShortDateTime",
    "LongDateTime",
    "ShortDateTime24",
    "LongDateTime24",
];

/// The directions of `Sort`.
pub(super) const ORDERS: &[&str] = &["Ascending", "Descending"];

/// What went wrong. The place in the list is the number of the kind, only `Custom` has a larger one.
const ERROR_KINDS: &[&str] = &[
    "None",
    "Sync",
    "MissingRequired",
    "CreatePermission",
    "EditPermissions",
    "DeletePermissions",
    "Conflict",
    "NotFound",
    "ConstraintViolated",
    "GeneratedValue",
    "ReadOnlyValue",
    "Validation",
    "Unknown",
    "Div0",
    "BadLanguageCode",
    "BadRegex",
    "InvalidFunctionUsage",
    "FileNotFound",
    "AnalysisError",
    "ReadPermission",
    "NotSupported",
    "InsufficientMemory",
    "QuotaExceeded",
    "Network",
    "Numeric",
    "InvalidArgument",
    "Internal",
    "NotApplicable",
    "Timeout",
    "ServiceUnavailable",
    "InvalidJSON",
    "Custom",
];

/// The value of a name in a list: a text, or the number of an `ErrorKind`. None: there is no such name.
pub(super) fn value(list: &str, name: &str) -> Option<Value> {
    let names = of(list)?;
    let place = names.iter().position(|known| *known == name)?;
    Some(match (list, name) {
        ("ErrorKind", "Custom") => code::CUSTOM.into(),
        ("ErrorKind", _) => place.into(),
        _ => name.into(),
    })
}

/// The names of a list. None: there is no such list.
pub(super) fn of(list: &str) -> Option<&'static [&'static str]> {
    match list {
        "TimeUnit" => Some(UNITS),
        "StartOfWeek" => Some(WEEK_STARTS),
        "DateTimeFormat" => Some(DATE_FORMATS),
        "ErrorKind" => Some(ERROR_KINDS),
        "SortOrder" => Some(ORDERS),
        _ => None,
    }
}

/// Finds a name. Capital letters do not count, so an author can also write `"days"`.
pub(super) fn find(names: &'static [&'static str], name: &str) -> Option<&'static str> {
    let mut names = names.iter().copied();
    names.find(|known| known.eq_ignore_ascii_case(name))
}
