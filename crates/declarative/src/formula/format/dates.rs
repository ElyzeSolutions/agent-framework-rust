//! Writes a date in a format.

use jiff::civil::DateTime;

use super::language::Language;
use super::picture::Piece;
use crate::formula::clock::FormulaClock;
use crate::formula::convert::Reason;
use crate::value::date::{Moment, half_hour};

/// Writes a date with one of the ready formats: `ShortDate`, `UTC` and so on.
pub(super) fn ready(
    moment: Moment,
    name: &str,
    language: Language,
    clock: &FormulaClock,
) -> Result<String, Reason> {
    let at = moment.civil();
    if name == "UTC" {
        let at = clock.timestamp(at);
        let at = at.ok_or("The date is outside of the calendar")?;
        return Ok(at.strftime("%Y-%m-%dT%H:%M:%S.%3fZ").to_string());
    }
    let (name, is_long_day) = match name.strip_suffix("24") {
        Some(name) => (name, true),
        None => (name, false),
    };
    let (date, time) = match name {
        "ShortDate" => (language.short_date, ""),
        "LongDate" => (language.long_date, ""),
        "ShortTime" => ("", language.short_time),
        "LongTime" => ("", language.long_time),
        "ShortDateTime" => (language.short_date, language.short_time),
        _ => (language.long_date, language.long_time),
    };
    let time = if is_long_day {
        time.trim_end_matches(" AM/PM")
    } else {
        time
    };
    let mut text = String::new();
    for format in [date, time].into_iter().filter(|format| !format.is_empty()) {
        if !text.is_empty() {
            text.push(' ');
        }
        if let super::picture::Picture::Date(sections) = super::picture::read(format)? {
            text.push_str(&write(
                at,
                sections.first().map_or(&[], Vec::as_slice),
                language,
            )?);
        }
    }
    Ok(text)
}

/// Writes a date with the signs of a format.
pub(super) fn write(at: DateTime, pieces: &[Piece], language: Language) -> Result<String, Reason> {
    let has_half = pieces
        .iter()
        .any(|piece| matches!(piece, Piece::Half { .. }));
    let is_minute = minutes(pieces);
    let mut text = String::new();
    let mut signs = pieces.iter().zip(&is_minute).peekable();
    while let Some((piece, is_minute)) = signs.next() {
        let sign = match piece {
            Piece::Fixed(fixed) => {
                text.push_str(fixed);
                continue;
            }
            Piece::Half { is_short } => {
                let [before, after] = language.halves;
                let half = if at.hour() < 12 { before } else { after };
                let most = if *is_short { 1 } else { usize::MAX };
                text.extend(half.chars().take(most));
                continue;
            }
            Piece::Exponent { .. } => continue,
            Piece::Sign(sign) => *sign,
        };
        let mut count = 1_usize;
        while signs.next_if(|next| *next == (piece, is_minute)).is_some() {
            count += 1;
        }
        let two = |value: i8| {
            if count > 1 {
                format!("{value:02}")
            } else {
                value.to_string()
            }
        };
        let weekday = at.weekday().to_sunday_zero_offset();
        let part = match (sign, count) {
            ('d', 1 | 2) => two(at.day()),
            ('d', _) => language.day(weekday, count == 3).to_owned(),
            ('m', _) if *is_minute => two(at.minute()),
            ('m', 1 | 2) => two(at.month()),
            ('m', _) => language.month(at.month(), count == 3).to_owned(),
            ('y', 1 | 2) => format!("{:02}", at.year() % 100),
            ('y', _) => format!("{:04}", at.year()),
            ('h', _) if has_half => two(half_hour(at)),
            ('h', _) => two(at.hour()),
            ('s', _) => two(at.second()),
            // The digits after the point of a second.
            ('0', 1..=7) => format!("{:09}", at.subsec_nanosecond())
                .chars()
                .take(count)
                .collect(),
            ('0', _) => {
                return Err("The format is wrong: a second has at most 7 digits".to_owned());
            }
            (other, count) => std::iter::repeat_n(other, count).collect(),
        };
        text.push_str(&part);
    }
    Ok(text)
}

/// Which `m` is a minute: with an hour before it or a second after it, and no other part of a date between them.
fn minutes(pieces: &[Piece]) -> Vec<bool> {
    let mut found = vec![false; pieces.len()];
    let mut second = None;
    for (index, piece) in pieces.iter().enumerate().rev() {
        match piece {
            Piece::Sign('s') => second = second.or(Some(index)),
            Piece::Sign('d' | 'y' | 'h') => second = None,
            Piece::Sign('m') => {
                let is_near = second.is_some_and(|second| second > index + 1);
                if let Some(found) = found.get_mut(index) {
                    *found = is_near;
                }
            }
            _ => {}
        }
    }
    let mut hour = None;
    for (index, (piece, found)) in pieces.iter().zip(&mut found).enumerate() {
        match piece {
            Piece::Sign('h') => hour = hour.or(Some(index)),
            Piece::Sign('d' | 'y') => hour = None,
            Piece::Sign('m') if !*found => {
                *found = hour.is_some_and(|hour| hour + 1 < index);
                if !*found {
                    hour = None;
                }
            }
            _ => {}
        }
    }
    found
}
