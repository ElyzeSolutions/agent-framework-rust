//! Reads a format of `Text`, such as `yyyy-mm-dd` or `#,##0.00;(#,##0.00)`.

use crate::formula::convert::Reason;

/// The most characters of a format.
const MAX_LENGTH: usize = 1000;

/// The most digits of an exponent, as in .NET.
const MAX_EXPONENT: usize = 10;

/// One sign of a format.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Piece {
    /// A text that stays as it is.
    Fixed(String),
    /// A sign that can have a meaning: a letter, `0`, `#`, `,`, `.` or `%`. A letter is small.
    Sign(char),
    /// `AM/PM`, or `A/P` for only the first letter.
    Half { is_short: bool },
    /// The exponent: `E+00`.
    Exponent {
        mark: char,
        has_plus: bool,
        digits: usize,
    },
}

/// What a format shows.
#[derive(Debug, PartialEq)]
pub(super) enum Picture {
    Date(Vec<Vec<Piece>>),
    Number(Vec<Vec<Piece>>),
}

/// Reads a format. Its sections are for numbers above zero, below zero, and zero.
pub(super) fn read(format: &str) -> Result<Picture, Reason> {
    let wrong = |what: &str| Err(format!("The format is wrong: {what}"));
    if format.len() > MAX_LENGTH {
        return wrong("it is too long");
    }
    if format.eq_ignore_ascii_case("g") || format.to_ascii_lowercase().contains("general") {
        return wrong("'General' is not supported");
    }
    if format.starts_with('/') {
        return wrong("it starts with '/'");
    }
    let mut scan = Scan {
        rest: format.chars().collect::<Vec<_>>().into_iter().peekable(),
        sections: vec![Vec::new()],
        has_date: false,
        has_number: false,
        is_no_number: false,
        has_colon: false,
        has_other_zero: false,
        months: 0,
    };
    while let Some(sign) = scan.rest.next() {
        scan.take(sign)?;
    }
    if scan.sections.len() > 3 {
        return wrong("it has more than three sections");
    }
    if scan.has_date {
        if scan.has_other_zero {
            return wrong("it is for a date and for a number");
        }
        return Ok(Picture::Date(scan.sections));
    }
    if scan.has_number && scan.is_no_number {
        return wrong("a number cannot have ':' or '/' without quotation marks");
    }
    Ok(Picture::Number(scan.sections))
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is a sign that was there, and they are independent"
)]
struct Scan {
    rest: std::iter::Peekable<std::vec::IntoIter<char>>,
    sections: Vec<Vec<Piece>>,
    has_date: bool,
    has_number: bool,
    /// A slash, or a colon with a digit after it. A date can have them.
    is_no_number: bool,
    has_colon: bool,
    /// A digit that is not a part of a second.
    has_other_zero: bool,
    months: usize,
}

impl Scan {
    fn take(&mut self, sign: char) -> Result<(), Reason> {
        let letter = sign.to_ascii_lowercase();
        self.months = if letter == 'm' { self.months + 1 } else { 0 };
        if self.months > 4 {
            return Err("The format is wrong: a month has at most four letters".to_owned());
        }
        let piece = match sign {
            '"' => Piece::Fixed(self.quoted()?),
            '\\' => {
                let next = self.rest.next();
                let next = next.ok_or("The format is wrong: it ends with '\\'")?;
                Piece::Fixed(next.to_string())
            }
            '?' | '[' | ']' | '_' | '*' | '@' => {
                return Err(
                    "The format is wrong: '?', '[', ']', '_', '*' and '@' need a '\\'".to_owned(),
                );
            }
            ';' => {
                self.sections.push(Vec::new());
                return Ok(());
            }
            '0' | '#' => {
                let is_second = sign == '0' && self.follows_second();
                self.has_other_zero |= !is_second;
                self.has_number = true;
                self.is_no_number |= self.has_colon;
                Piece::Sign(sign)
            }
            'a' | 'A' => {
                if let Some(half) = self.half(sign)? {
                    half
                } else {
                    self.has_date = true;
                    Piece::Fixed(sign.to_string())
                }
            }
            'e' | 'E' if self.has_number && !self.has_date => self.exponent(sign)?,
            _ if matches!(letter, 'm' | 'd' | 'y' | 'h' | 's') => {
                self.has_date = true;
                Piece::Sign(letter)
            }
            '.' | ',' | '%' => Piece::Sign(sign),
            _ => {
                self.is_no_number |= sign == '/';
                self.has_colon |= sign == ':';
                Piece::Fixed(sign.to_string())
            }
        };
        if let Some(section) = self.sections.last_mut() {
            section.push(piece);
        }
        Ok(())
    }

    fn quoted(&mut self) -> Result<String, Reason> {
        let mut text = String::new();
        for next in self.rest.by_ref() {
            if next == '"' {
                return Ok(text);
            }
            text.push(next);
        }
        Err("The format is wrong: a quotation mark is not closed".to_owned())
    }

    /// True in `ss.000`: the zeros are parts of a second.
    fn follows_second(&self) -> bool {
        let mut before = self.sections.last().into_iter().flatten().rev().peekable();
        while before
            .next_if(|piece| **piece == Piece::Sign('0'))
            .is_some()
        {}
        before.next_if(|piece| **piece == Piece::Sign('.'));
        before.next() == Some(&Piece::Sign('s'))
    }

    /// `AM/PM` or `A/P` in capital letters.
    fn half(&mut self, first: char) -> Result<Option<Piece>, Reason> {
        for (rest, is_short) in [("M/PM", false), ("/P", true)] {
            let next: String = self.rest.clone().take(rest.len()).collect();
            if !next.eq_ignore_ascii_case(rest) {
                continue;
            }
            if first != 'A' || next != rest {
                return Err("The format is wrong: 'AM/PM' needs capital letters".to_owned());
            }
            self.rest.nth(rest.len() - 1);
            self.has_date = true;
            return Ok(Some(Piece::Half { is_short }));
        }
        Ok(None)
    }

    /// `E+00`, `E-0` or `E0` after the digits. Another `E` is only a letter.
    fn exponent(&mut self, mark: char) -> Result<Piece, Reason> {
        let mut after = self.rest.clone();
        let sign = after.next_if(|next| matches!(next, '+' | '-'));
        let mut digits = 0;
        let mut signs = usize::from(sign.is_some());
        while let Some(next) = after.next_if(|next| matches!(next, '0' | '#')) {
            digits += usize::from(next == '0');
            signs += 1;
        }
        if signs == usize::from(sign.is_some()) {
            if after.peek().is_none() && sign.is_none() {
                return Err("The format is wrong: it ends with 'E'".to_owned());
            }
            return Ok(Piece::Fixed(mark.to_string()));
        }
        self.rest = after;
        if self
            .rest
            .peek()
            .is_some_and(|next| matches!(next, '.' | '%'))
        {
            return Err("The format is wrong: nothing can follow the exponent".to_owned());
        }
        Ok(Piece::Exponent {
            mark,
            has_plus: sign == Some('+'),
            digits: digits.clamp(1, MAX_EXPONENT),
        })
    }
}
