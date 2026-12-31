//! Texts of dates and numbers, and back.
//!
//! The forms are the ones of `PowerFx`: `yyyy-mm-dd`, `#,##0.00`. A form that Microsoft refuses is an error here too.

mod dates;
pub(super) mod html;
mod language;
mod numbers;
mod picture;
mod read_date;
mod read_number;

use std::cmp::Ordering;

pub(super) use language::{AMERICAN, Language};
pub(super) use read_date::{of_iso, read as read_date};
pub(super) use read_number::read as read_number;

use super::clock::FormulaClock;
use super::convert::Reason;
use super::options::DATE_FORMATS;
use crate::value::Number;
use crate::value::date::{DateKind, Moment};
use picture::Picture;

/// Writes a number or a date in a format, or with the name of a ready one.
pub(super) fn write(
    value: Number,
    format: &str,
    language: Language,
    clock: &FormulaClock,
) -> Result<String, Reason> {
    let number = value.to_decimal();
    let number = number.ok_or("The number is too large for a format")?;
    let moment = || {
        let moment = value.as_moment();
        let moment = moment.or_else(|| Moment::of_days(DateKind::DateTime, number));
        moment.ok_or("The number is too large for a date")
    };
    if DATE_FORMATS.contains(&format) {
        return dates::ready(moment()?, format, language, clock);
    }
    match picture::read(format)? {
        Picture::Number(sections) => Ok(numbers::write(number, &sections, language)),
        Picture::Date(sections) => {
            let index = match number.cmp(&rust_decimal::Decimal::ZERO) {
                Ordering::Greater => 0,
                Ordering::Less => 1,
                Ordering::Equal => 2,
            };
            let section = sections.get(index).filter(|section| !section.is_empty());
            let section = section.or(sections.first());
            let pieces = section.map_or(&[][..], Vec::as_slice);
            dates::write(moment()?.civil(), pieces, language)
        }
    }
}
