//! Finds the places where the text of a paragraph can be cut for the eye.
//!
//! A good place is after a sentence or a word, and not inside a link, code, an address or emphasis. The search takes
//! each character one time.

use serde::{Deserialize, Serialize};

/// With more open signs than this, no place is safe until the paragraph ends.
const OPEN: usize = 64;

/// The search. All places count bytes from the start of the text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Safe {
    /// The place after the last sentence, or after the last line that nothing can cut.
    sentence: usize,
    /// The place after the last word that does not end with a digit.
    word: usize,
    at: usize,
    mode: Mode,
    open: Vec<Open>,
    before: char,
    /// The last character ends a sentence, if a space follows.
    stop: bool,
    /// The last word ends with a digit. More digits can follow after the space.
    digit: bool,
    /// Too many signs are open.
    lost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Open {
    Bracket,
    Emphasis(char, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    Plain,
    /// After `\`.
    Escape,
    /// The first signs of a code span.
    Ticks(usize),
    /// In a code span that `length` signs close. `run` counts the last signs.
    Code {
        length: usize,
        run: usize,
    },
    /// Signs of emphasis, and the character before them.
    Signs(char, usize, char),
    /// After `]`.
    Bracket,
    /// The address of a link, until its `)`.
    Target {
        depth: usize,
        quote: Option<char>,
        escaped: bool,
    },
    /// After `<`.
    Angle,
    /// In `<address>`.
    Address,
}

impl Default for Safe {
    fn default() -> Self {
        Self {
            sentence: 0,
            word: 0,
            at: 0,
            mode: Mode::Plain,
            open: Vec::new(),
            before: ' ',
            stop: false,
            digit: false,
            lost: false,
        }
    }
}

impl Safe {
    /// The best place after `from`: after a sentence, or else after a word.
    pub(super) fn cut(&self, from: usize) -> Option<usize> {
        [self.sentence, self.word]
            .into_iter()
            .find(|place| *place > from)
    }

    /// Whether a stored search fits to its text. `waiting` is the text from `start` to `end`, which is not out.
    pub(super) fn fits(&self, start: usize, end: usize, waiting: &str) -> bool {
        // Each sign that is counted stands in the text before `at`.
        let counts = match self.mode {
            Mode::Ticks(count) | Mode::Signs(_, count, _) => [count, 0],
            Mode::Code { length, run } => [length, run],
            Mode::Target { depth: 0, .. } => return false,
            Mode::Target { depth, .. } => [depth, 0],
            Mode::Plain | Mode::Escape | Mode::Bracket | Mode::Angle | Mode::Address => [0, 0],
        };
        let open = self.open.iter().map(|open| match open {
            Open::Bracket => 0,
            Open::Emphasis(_, count) => *count,
        });
        self.at <= end
            && open.chain(counts).all(|count| count <= self.at)
            && [self.sentence, self.word]
                .iter()
                .all(|place| waiting.is_char_boundary(place.saturating_sub(start)))
    }

    /// A new paragraph starts at `at`, or a line that is no paragraph. The places before stay.
    pub(super) fn restart(&mut self, at: usize) {
        let Self { sentence, word, .. } = *self;
        *self = Self {
            sentence,
            word,
            at,
            ..Self::default()
        };
    }

    /// The text can be cut at `at`, whatever comes next.
    pub(super) fn mark(&mut self, at: usize) {
        self.sentence = at;
        self.word = at;
    }

    /// Reads more text of the paragraph. It starts at the place `at`.
    pub(super) fn feed(&mut self, at: usize, text: &str) {
        self.at = at;
        for char in text.chars() {
            self.at += char.len_utf8();
            self.next(char);
        }
    }

    fn next(&mut self, char: char) {
        match self.mode {
            Mode::Plain => self.plain(char),
            Mode::Escape => {
                self.mode = Mode::Plain;
                if matches!(char, ' ' | '\t' | '\n') {
                    self.plain(char);
                } else {
                    self.word_goes_on(char);
                }
            }
            Mode::Ticks(count) if char == '`' => self.mode = Mode::Ticks(count + 1),
            Mode::Code { length, run } if char == '`' => {
                self.mode = Mode::Code {
                    length,
                    run: run + 1,
                }
            }
            Mode::Code { length, run } if run == length => self.leave('`', char),
            Mode::Ticks(length) | Mode::Code { length, .. } => {
                self.mode = Mode::Code { length, run: 0 }
            }
            Mode::Signs(sign, count, before) if char == sign => {
                self.mode = Mode::Signs(sign, count + 1, before);
            }
            Mode::Signs(sign, count, before) => {
                self.emphasis(sign, count, before, char);
                self.leave(sign, char);
            }
            Mode::Bracket if char == '(' => {
                self.mode = Mode::Target {
                    depth: 1,
                    quote: None,
                    escaped: false,
                }
            }
            Mode::Bracket => self.leave(']', char),
            Mode::Target {
                depth,
                quote,
                escaped,
            } => self.target(char, depth, quote, escaped),
            Mode::Angle if char.is_ascii_alphabetic() => self.mode = Mode::Address,
            Mode::Address if char == '>' => {
                self.mode = Mode::Plain;
                self.word_goes_on(char);
            }
            Mode::Address if !char.is_whitespace() => {}
            Mode::Angle | Mode::Address => self.leave('<', char),
        }
    }

    /// `last` was the last character of something, and `char` comes after it.
    fn leave(&mut self, last: char, char: char) {
        self.mode = Mode::Plain;
        self.word_goes_on(last);
        self.plain(char);
    }

    fn word_goes_on(&mut self, char: char) {
        self.before = char;
        self.stop = matches!(char, '.' | '!' | '?' | '…');
        self.digit = char.is_numeric();
    }

    fn plain(&mut self, char: char) {
        match char {
            ' ' | '\t' | '\n' => {
                if self.open.is_empty() && !self.lost {
                    if self.stop {
                        self.sentence = self.at;
                    }
                    if self.stop || !self.digit {
                        self.word = self.at;
                    }
                }
                self.stop = false;
                self.before = ' ';
            }
            // Perhaps the first half of a line end.
            '\r' => {}
            '\\' => self.mode = Mode::Escape,
            '`' => self.mode = Mode::Ticks(1),
            '<' => self.mode = Mode::Angle,
            '*' | '_' | '~' => self.mode = Mode::Signs(char, 1, self.before),
            '[' => {
                self.push(Open::Bracket);
                self.word_goes_on(char);
            }
            ']' => match self.open.iter().rposition(|open| *open == Open::Bracket) {
                Some(at) => {
                    self.open.truncate(at);
                    self.mode = Mode::Bracket;
                }
                None => self.word_goes_on(char),
            },
            _ => self.word_goes_on(char),
        }
    }

    fn push(&mut self, open: Open) {
        if self.open.len() < OPEN {
            self.open.push(open);
        } else {
            self.lost = true;
        }
    }

    fn target(&mut self, char: char, depth: usize, quote: Option<char>, escaped: bool) {
        let (depth, quote) = match (char, quote) {
            _ if escaped => (depth, quote),
            (_, Some(open)) if char == open => (depth, None),
            (_, Some(_)) => (depth, quote),
            // A title starts after a space. In an address, the sign is a character like the others.
            ('"' | '\'', None) if self.before == ' ' => (depth, Some(char)),
            ('(', None) => (depth + 1, None),
            (')', None) => (depth - 1, None),
            _ => (depth, None),
        };
        self.before = if char.is_whitespace() { ' ' } else { char };
        if depth == 0 {
            self.mode = Mode::Plain;
            self.word_goes_on(char);
        } else {
            self.mode = Mode::Target {
                depth,
                quote,
                escaped: !escaped && char == '\\',
            };
        }
    }

    /// Signs of emphasis open or close, as `CommonMark` says: it depends on the characters around them.
    fn emphasis(&mut self, sign: char, count: usize, before: char, after: char) {
        if sign == '~' && count != 2 {
            return;
        }
        let mark = |char: char| !char.is_alphanumeric() && !char.is_whitespace();
        let left =
            !after.is_whitespace() && (!mark(after) || before.is_whitespace() || mark(before));
        let right =
            !before.is_whitespace() && (!mark(before) || after.is_whitespace() || mark(after));
        let opens = left && (sign != '_' || !right || mark(before));
        let closes = right && (sign != '_' || !left || mark(after));
        let mut count = count;
        while closes && count > 0 {
            let inner = self
                .open
                .iter()
                .rposition(|open| *open == Open::Bracket)
                .map_or(0, |at| at + 1);
            let same = |open: &Open| matches!(open, Open::Emphasis(other, _) if *other == sign);
            let Some(at) = self
                .open
                .iter()
                .skip(inner)
                .rposition(same)
                .map(|at| at + inner)
            else {
                break;
            };
            let Some(Open::Emphasis(_, length)) = self.open.get(at).copied() else {
                break;
            };
            self.open.truncate(at);
            if length > count {
                self.open.push(Open::Emphasis(sign, length - count));
            }
            count = count.saturating_sub(length);
        }
        if opens && count > 0 {
            self.push(Open::Emphasis(sign, count));
        }
    }
}
