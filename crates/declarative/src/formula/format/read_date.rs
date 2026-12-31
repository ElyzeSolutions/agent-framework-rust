//! Reads a date that a person or a program wrote: `2024-01-05T14:30:00Z`, `1/5/2024 2:30 PM`, `5. Januar 2024`.

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::Offset;

use super::language::{AMERICAN, Language};
use crate::formula::clock::FormulaClock;
use crate::value::date::{DateKind, EPOCH, Moment};

/// The most parts of a text that can be a date. A longer one is no date.
const MAX_TOKENS: usize = 40;

/// The date of a text in the form of ISO 8601, as a formula writes it. None: it is another text.
pub(in crate::formula) fn of_iso(text: &str, clock: &FormulaClock) -> Option<Moment> {
    let has_shape = |shape: &str| {
        let start = text.as_bytes().get(..shape.len());
        start.is_some_and(|start| {
            let mut pairs = start.iter().zip(shape.bytes());
            pairs.all(|(byte, wanted)| match wanted {
                b'0' => byte.is_ascii_digit(),
                wanted => *byte == wanted,
            })
        })
    };
    let is_date = has_shape("0000-00-00") && (text.len() == 10 || has_shape("0000-00-00T00:00:00"));
    if text.len() > 40 || !is_date && !has_shape("00:00:00") {
        return None;
    }
    read(text, AMERICAN, clock)
}

/// The date, the time or both of a text. None: it is none.
///
/// A text with a zone gets the time on the wall of the clock.
pub(in crate::formula) fn read(
    text: &str,
    language: Language,
    clock: &FormulaClock,
) -> Option<Moment> {
    let mut found = Found::default();
    let tokens = tokens(text)?;
    let mut rest = tokens.as_slice();
    while let Some((token, after)) = rest.split_first() {
        rest = found.take(token, after, language)?;
    }
    found.moment(language, clock)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token<'t> {
    Digits(&'t str),
    Word(&'t str),
    Sign(char),
    Space,
}

fn tokens(text: &str) -> Option<Vec<Token<'_>>> {
    let mut rest = text.trim();
    let mut tokens = Vec::new();
    while let Some(first) = rest.chars().next() {
        if tokens.len() == MAX_TOKENS {
            return None;
        }
        let is_same = |c: char| {
            if first.is_ascii_digit() {
                c.is_ascii_digit()
            } else if first.is_alphabetic() {
                c.is_alphabetic()
            } else {
                first.is_whitespace() && c.is_whitespace()
            }
        };
        let end = rest.find(|c: char| !is_same(c)).unwrap_or(rest.len());
        let (part, after) = rest.split_at_checked(end.max(first.len_utf8()))?;
        tokens.push(if first.is_ascii_digit() {
            Token::Digits(part)
        } else if first.is_alphabetic() {
            Token::Word(part)
        } else if first.is_whitespace() {
            Token::Space
        } else {
            Token::Sign(first)
        });
        rest = after;
    }
    Some(tokens)
}

/// The parts of a date in the order of the text.
#[derive(Default)]
struct Found {
    /// A number and how many digits it has.
    numbers: Vec<(i16, usize)>,
    month: Option<i8>,
    weekday: Option<i8>,
    time: Option<Clocked>,
    offset: Option<Offset>,
    /// The part before was the time, so a zone can follow.
    is_after_time: bool,
}

/// The time of a text.
struct Clocked {
    /// None: it looks like a time, but it does not exist.
    time: Option<Time>,
    /// `24:00` is the start of the next day.
    is_next_day: bool,
}

type Rest<'s, 't> = &'s [Token<'t>];

impl Found {
    /// Reads one part and gives the tokens after it.
    fn take<'s, 't>(
        &mut self,
        token: &Token<'t>,
        rest: Rest<'s, 't>,
        language: Language,
    ) -> Option<Rest<'s, 't>> {
        match *token {
            Token::Space => Some(rest),
            Token::Digits(digits) => {
                if self.time.is_none()
                    && let Some((time, rest)) = read_time(digits, rest)
                {
                    return self.set_time(time, rest);
                }
                self.is_after_time = false;
                self.numbers.push((digits.parse().ok()?, digits.len()));
                (self.numbers.len() <= 3).then_some(rest)
            }
            Token::Word(word) => self.word(word, rest, language),
            Token::Sign(sign @ ('+' | '-')) if self.is_after_time => {
                let (offset, rest) = read_offset(sign, rest)?;
                self.offset = Some(offset);
                self.is_after_time = false;
                Some(rest)
            }
            Token::Sign('-' | '/' | '.' | ',') if self.is_open() => Some(rest),
            Token::Sign(_) => None,
        }
    }

    fn set_time<'s, 't>(&mut self, time: Clocked, rest: Rest<'s, 't>) -> Option<Rest<'s, 't>> {
        time.time?;
        self.time = Some(time);
        self.is_after_time = true;
        Some(rest)
    }

    /// True after the first part of a date.
    fn is_open(&self) -> bool {
        !self.numbers.is_empty() || self.month.is_some() || self.weekday.is_some()
    }

    fn word<'s, 't>(
        &mut self,
        word: &str,
        rest: Rest<'s, 't>,
        language: Language,
    ) -> Option<Rest<'s, 't>> {
        let name = word.to_lowercase();
        // The language of the author comes first: `mar.` is a Tuesday in French, and March in English.
        for language in [language, AMERICAN] {
            if self.month.is_none()
                && let Some(month) = language.month_of(&name)
            {
                self.month = Some(month);
                return Some(rest);
            }
            if self.weekday.is_none()
                && let Some(day) = language.day_of(&name)
            {
                self.weekday = Some(day);
                // `terça-feira` has two words.
                let feira = [Token::Sign('-'), Token::Word("feira")];
                return Some(rest.strip_prefix(&feira[..]).unwrap_or(rest));
            }
        }
        match name.as_str() {
            // Between a date and a time, with digits on both sides.
            "t" if self.numbers.len() == 3 && matches!(rest.first(), Some(Token::Digits(_))) => {
                let (Token::Digits(hour), after) = rest.split_first()? else {
                    return None;
                };
                let (time, rest) = read_time(hour, after)?;
                self.set_time(time, rest)
            }
            "z" | "gmt" | "utc" if self.is_after_time => {
                self.is_after_time = false;
                self.offset = Some(Offset::UTC);
                Some(rest)
            }
            // `5 de enero de 2024`.
            "de" if language.long_date.contains("\"de\"") => Some(rest),
            _ => None,
        }
    }

    fn moment(self, language: Language, clock: &FormulaClock) -> Option<Moment> {
        let is_empty = self.numbers.is_empty() && self.month.is_none();
        let Some(clocked) = self.time.as_ref() else {
            let date = self.date(language, clock)?;
            return Moment::of(DateKind::Date, date.at(0, 0, 0, 0));
        };
        let time = clocked.time?;
        if is_empty {
            // A zone says nothing without a date, because its hour changes in spring and autumn.
            let is_time = self.weekday.is_none();
            return is_time.then(|| Moment::of(DateKind::Time, EPOCH.date().to_datetime(time)))?;
        }
        let mut date = self.date(language, clock)?;
        if clocked.is_next_day {
            date = date.tomorrow().ok()?;
        }
        let at = date.to_datetime(time);
        let at = match self.offset {
            Some(offset) => clock.wall(offset.to_timestamp(at).ok()?),
            None => clock.valid(at),
        };
        Moment::of(DateKind::DateTime, at)
    }

    fn date(&self, language: Language, clock: &FormulaClock) -> Option<Date> {
        let this_year = || clock.now().map(DateTime::year);
        let is_year = |(number, digits): (i16, usize)| digits > 2 || number > 31;
        let short = |(number, _): (i16, usize)| i8::try_from(number).ok();
        let (year, month, day) = match (self.month, self.numbers.as_slice()) {
            (Some(month), [one]) if is_year(*one) => (full_year(*one), month, 1),
            (Some(month), [day]) => (this_year()?, month, short(*day)?),
            (Some(month), [year, day]) if is_year(*year) => (full_year(*year), month, short(*day)?),
            (Some(month), [day, year]) => (full_year(*year), month, short(*day)?),
            (None, [first, second]) => {
                let (month, day) = in_order(language, *first, *second);
                (this_year()?, short(month)?, short(day)?)
            }
            (None, [year, month, day]) if year.1 > 2 => {
                (full_year(*year), short(*month)?, short(*day)?)
            }
            (None, [first, second, year]) => {
                let (month, day) = in_order(language, *first, *second);
                (full_year(*year), short(month)?, short(day)?)
            }
            _ => return None,
        };
        let date = Date::new(year, month, day).ok()?;
        let weekday = date.weekday().to_sunday_zero_offset();
        let is_right = self.weekday.is_none_or(|wanted| wanted == weekday);
        is_right.then_some(date)
    }
}

/// The month and the day.
fn in_order<T>(language: Language, first: T, second: T) -> (T, T) {
    if language.is_month_first {
        (first, second)
    } else {
        (second, first)
    }
}

/// A year with two digits is between 1950 and 2049.
fn full_year((number, digits): (i16, usize)) -> i16 {
    match number {
        _ if digits > 2 => number,
        0..50 => number + 2000,
        _ => number + 1900,
    }
}

/// `14:30:15.5`, `2:30 PM` or `2 PM`. None: no time starts here.
fn read_time<'s, 't>(hour: &str, rest: Rest<'s, 't>) -> Option<(Clocked, Rest<'s, 't>)> {
    let mut parts = [0_i8; 2];
    let mut nanos = 0;
    let mut rest = rest;
    let mut is_time = false;
    let mut is_right = hour.len() <= 2;
    for part in &mut parts {
        let [Token::Sign(':'), Token::Digits(digits), after @ ..] = rest else {
            break;
        };
        is_time = true;
        is_right &= digits.len() <= 2;
        *part = digits.parse().unwrap_or(-1);
        rest = after;
    }
    if is_time && let [Token::Sign('.'), Token::Digits(digits), after @ ..] = rest {
        let digits = format!("{digits:0<3}");
        let millis = digits.get(..3).and_then(|digits| digits.parse().ok());
        nanos = millis.map_or(0, |millis: i32| millis * 1_000_000);
        rest = after;
    }
    let after = rest.strip_prefix(&[Token::Space]).unwrap_or(rest);
    let half = match after {
        [Token::Word(word), after @ ..] => match word.to_ascii_lowercase().as_str() {
            "am" | "a" => Some((0, after)),
            "pm" | "p" => Some((12, after)),
            _ => None,
        },
        _ => None,
    };
    if !is_time && half.is_none() {
        return None;
    }
    let mut hour: i8 = hour.parse().unwrap_or(-1);
    if let Some((more, after)) = half {
        is_right &= (1..=12).contains(&hour);
        hour = hour % 12 + more;
        rest = after;
    }
    let [minute, second] = parts;
    let is_next_day = hour == 24 && parts == [0, 0] && nanos == 0;
    let time = Time::new(if is_next_day { 0 } else { hour }, minute, second, nanos);
    let time = time.ok().filter(|_| is_right);
    Some((Clocked { time, is_next_day }, rest))
}

/// `+02:00`, `+0200` or `+02`.
fn read_offset<'s, 't>(sign: char, rest: Rest<'s, 't>) -> Option<(Offset, Rest<'s, 't>)> {
    let (hours, minutes, rest) = match rest {
        [
            Token::Digits(hours),
            Token::Sign(':'),
            Token::Digits(minutes),
            rest @ ..,
        ] => (*hours, *minutes, rest),
        [Token::Digits(both), rest @ ..] if both.len() == 4 => {
            let (hours, minutes) = both.split_at_checked(2)?;
            (hours, minutes, rest)
        }
        [Token::Digits(hours), rest @ ..] => (*hours, "0", rest),
        _ => return None,
    };
    let (hours, minutes): (i32, i32) = (hours.parse().ok()?, minutes.parse().ok()?);
    if hours > 14 || minutes > 59 {
        return None;
    }
    let seconds = (hours * 60 + minutes) * 60;
    let seconds = if sign == '-' { -seconds } else { seconds };
    Offset::from_seconds(seconds)
        .ok()
        .map(|offset| (offset, rest))
}
