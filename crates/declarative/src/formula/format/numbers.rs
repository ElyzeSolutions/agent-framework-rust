//! Writes a number in a format. It works with the digits as a text, so no step can round or overflow.

use std::fmt::Write as _;

use rust_decimal::Decimal;

use super::language::Language;
use super::picture::Piece;

/// The digits of a number that is not negative, without zeros at the start.
#[derive(Clone)]
struct Digits {
    digits: Vec<u8>,
    /// How many of them are before the point. A negative number counts zeros after the point.
    point: i64,
}

/// Writes a number with the section for its sign.
pub(super) fn write(value: Decimal, sections: &[Vec<Piece>], language: Language) -> String {
    let section = |index: usize| sections.get(index).map_or(&[][..], Vec::as_slice);
    let is_negative = value.is_sign_negative() && !value.is_zero();
    let has_own = is_negative && !section(1).is_empty();
    let shape = Shape::of(section(usize::from(has_own)));
    let digits = shape.fit(Digits::of(value));
    if digits.digits.is_empty() {
        // A number that is rounded to zero is zero, and zero has no sign.
        let pieces = section(if section(2).is_empty() { 0 } else { 2 });
        let shape = Shape::of(pieces);
        let digits = shape.fit(Digits::of(Decimal::ZERO));
        return shape.write(&digits, language);
    }
    let text = shape.write(&digits, language);
    if is_negative && !has_own {
        format!("-{text}")
    } else {
        text
    }
}

impl Digits {
    fn of(value: Decimal) -> Self {
        let mut digits = value.mantissa().unsigned_abs().to_string().into_bytes();
        let point = signed(digits.len()) - i64::from(value.scale());
        while digits.last() == Some(&b'0') {
            digits.pop();
        }
        let point = if digits.is_empty() { 0 } else { point };
        Self { digits, point }
    }

    /// Rounds to places after the point. The half goes away from zero.
    fn round(&mut self, places: usize) {
        let keep = self.point + signed(places);
        let Ok(keep) = usize::try_from(keep) else {
            *self = Self {
                digits: Vec::new(),
                point: 0,
            };
            return;
        };
        let is_up = self.digits.get(keep).is_some_and(|digit| *digit >= b'5');
        self.digits.truncate(keep);
        if is_up {
            while self.digits.last() == Some(&b'9') {
                self.digits.pop();
            }
            if let Some(last) = self.digits.last_mut() {
                *last += 1;
            } else {
                self.digits.push(b'1');
                self.point += 1;
            }
        }
        while self.digits.last() == Some(&b'0') {
            self.digits.pop();
        }
        if self.digits.is_empty() {
            self.point = 0;
        }
    }

    /// The digit at a place before the point (0 is the last one) or after it (-1 is the first one).
    fn at(&self, place: i64) -> u8 {
        let index = usize::try_from(self.point - 1 - place).ok();
        let digit = index.and_then(|index| self.digits.get(index));
        digit.copied().unwrap_or(b'0')
    }
}

/// What the signs of a section mean together.
struct Shape<'p> {
    pieces: &'p [Piece],
    /// The piece with the point, or the end.
    point: usize,
    /// The places before the point.
    whole: usize,
    /// The places after the point.
    fraction: usize,
    /// After this number of places a zero is written too.
    least_fraction: usize,
    has_groups: bool,
    /// How many digits the point moves to the right.
    shift: i64,
    has_exponent: bool,
}

impl<'p> Shape<'p> {
    fn of(pieces: &'p [Piece]) -> Self {
        let is_digit = |piece: &Piece| matches!(piece, Piece::Sign('0' | '#'));
        let point = pieces.iter().position(|piece| *piece == Piece::Sign('.'));
        let point = point.unwrap_or(pieces.len());
        let (whole, after) = pieces.split_at_checked(point).unwrap_or((pieces, &[]));
        let digits = after.iter().filter(|piece| is_digit(piece));
        let zeros = digits.clone().enumerate();
        let zeros = zeros.filter(|(_, piece)| **piece == Piece::Sign('0'));
        let last_zero = zeros.last().map_or(0, |(index, _)| index + 1);
        let mut shape = Self {
            pieces,
            point,
            whole: whole.iter().filter(|piece| is_digit(piece)).count(),
            fraction: digits.count(),
            least_fraction: last_zero,
            has_groups: false,
            shift: 0,
            has_exponent: false,
        };
        for piece in pieces {
            match piece {
                Piece::Sign('%') => shape.shift += 2,
                Piece::Exponent { .. } => shape.has_exponent = true,
                _ => {}
            }
        }
        shape.has_groups = shape.read_commas(whole);
        // A comma between the digits after the point has no meaning.
        shape.read_commas(after);
        shape
    }

    /// A comma after the last digit divides by thousand. True: there is one between digits, which makes groups.
    fn read_commas(&mut self, part: &[Piece]) -> bool {
        let mut has_groups = false;
        let mut commas = 0_i64;
        let mut has_digit = false;
        for piece in part {
            match piece {
                Piece::Sign('0' | '#') => {
                    has_groups |= has_digit && commas > 0;
                    has_digit = true;
                    commas = 0;
                }
                Piece::Sign(',') if has_digit => commas += 1,
                _ => {}
            }
        }
        self.shift -= 3 * commas;
        has_groups
    }

    /// Moves the point and rounds to the places of the section.
    fn fit(&self, mut digits: Digits) -> Digits {
        if digits.digits.is_empty() {
            return digits;
        }
        digits.point += self.shift;
        if self.has_exponent {
            digits.round_all(self.whole + self.fraction);
        } else {
            digits.round(self.fraction);
        }
        digits
    }

    fn write(&self, digits: &Digits, language: Language) -> String {
        let exponent = if self.has_exponent && !digits.digits.is_empty() {
            digits.point - signed(self.whole)
        } else {
            0
        };
        let digits = Digits {
            digits: digits.digits.clone(),
            point: digits.point - exponent,
        };
        let mut writer = Writer {
            shape: self,
            digits: &digits,
            language,
            text: String::new(),
            whole: 0,
            fraction: 0,
            is_started: false,
        };
        for (index, piece) in self.pieces.iter().enumerate() {
            writer.piece(index, piece, exponent);
        }
        writer.text
    }
}

impl Digits {
    /// Keeps this many digits, wherever the point is.
    fn round_all(&mut self, most: usize) {
        let point = self.point;
        self.point = signed(most);
        self.round(0);
        // A digit more on the left moves the point.
        self.point = point + (self.point - signed(most));
    }
}

/// Writes the pieces from left to right.
struct Writer<'s> {
    shape: &'s Shape<'s>,
    digits: &'s Digits,
    language: Language,
    text: String,
    /// The places before the point that are behind us.
    whole: usize,
    fraction: usize,
    is_started: bool,
}

impl Writer<'_> {
    fn piece(&mut self, index: usize, piece: &Piece, exponent: i64) {
        let is_whole = index < self.shape.point;
        match piece {
            Piece::Fixed(text) => self.text.push_str(text),
            Piece::Sign('.') if index == self.shape.point => self.point(),
            // Only the first point counts.
            Piece::Sign('.') | Piece::Half { .. } => {}
            Piece::Sign(sign @ ('0' | '#')) if is_whole => self.whole(*sign == '0'),
            Piece::Sign('0' | '#') => self.fraction(),
            Piece::Sign(',') => {
                let is_first = is_whole && self.whole == 0;
                if is_first {
                    self.text.push(',');
                }
            }
            Piece::Sign(sign) => self.text.push(*sign),
            Piece::Exponent {
                mark,
                has_plus,
                digits,
            } => {
                self.text.push(*mark);
                if exponent < 0 {
                    self.text.push('-');
                } else if *has_plus {
                    self.text.push('+');
                }
                let exponent = exponent.unsigned_abs();
                let _ = write!(self.text, "{exponent:0digits$}");
            }
        }
    }

    /// A place before the point. The first one also writes the digits that have no place.
    fn whole(&mut self, is_zero: bool) {
        let place = signed(self.shape.whole - self.whole) - 1;
        if self.whole == 0 {
            for place in (place + 1..self.digits.point).rev() {
                self.digit(place);
            }
        }
        self.whole += 1;
        if self.is_started || is_zero || place < self.digits.point {
            self.digit(place);
        }
    }

    fn digit(&mut self, place: i64) {
        self.is_started = true;
        self.text.push(char::from(self.digits.at(place)));
        if self.shape.has_groups && place > 0 && place % 3 == 0 {
            self.text.push_str(self.language.group);
        }
    }

    fn point(&mut self) {
        if self.shape.whole == 0 && self.shape.fraction > 0 {
            for place in (0..self.digits.point).rev() {
                self.digit(place);
            }
        }
        if self.shape.fraction == 0 {
            self.text.push('.');
        } else if self.shown() > 0 {
            self.text.push(self.language.decimal);
        }
    }

    /// How many places after the point are visible.
    fn shown(&self) -> usize {
        let used = signed(self.digits.digits.len()) - self.digits.point;
        let used = usize::try_from(used).unwrap_or_default();
        used.max(self.shape.least_fraction).min(self.shape.fraction)
    }

    fn fraction(&mut self) {
        self.fraction += 1;
        if self.fraction <= self.shown() {
            let digit = self.digits.at(-signed(self.fraction));
            self.text.push(char::from(digit));
        }
    }
}

fn signed(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}
