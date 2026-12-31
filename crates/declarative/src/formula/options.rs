//! The fixed names that some functions take: `TimeUnit.Days`.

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

/// The names of a list. None: there is no such list.
pub(super) fn of(list: &str) -> Option<&'static [&'static str]> {
    match list {
        "TimeUnit" => Some(UNITS),
        "StartOfWeek" => Some(WEEK_STARTS),
        "DateTimeFormat" => Some(DATE_FORMATS),
        "SortOrder" => Some(&["Ascending", "Descending"]),
        _ => None,
    }
}

/// Finds a name. Capital letters do not count, so an author can also write `"days"`.
pub(super) fn find(names: &'static [&'static str], name: &str) -> Option<&'static str> {
    let mut names = names.iter().copied();
    names.find(|known| known.eq_ignore_ascii_case(name))
}
