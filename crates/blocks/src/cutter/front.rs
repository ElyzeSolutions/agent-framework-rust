//! The start of a line that is not complete: is it certain what the line will be?
//!
//! It takes one character at a time and keeps only a few facts, so a very long line costs no more than its length.

use serde::{Deserialize, Serialize};

use super::line::LABEL;

/// What is known about the line until now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Front {
    state: State,
    starts: Starts,
    /// The signs before the text are the signs of an item or a quote.
    inside: bool,
    /// Until now, the line can be the separator of a table.
    separator: bool,
    /// The last character was `\r`: the first half of a line end, or a character like the others.
    half_end: bool,
}

/// Whether the line starts a heading, a quote or a list item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Starts {
    No,
    /// It has the sign of an item, but it can still be a rule: `- - -`.
    Perhaps,
    Yes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum State {
    /// Only spaces since the start of the line or since the last sign of an item or a quote.
    Start,
    Hashes(usize),
    /// One sign of `-*_+=`.
    Sign(char),
    /// More signs, perhaps with spaces. `gap` means that the last character was a space.
    Signs {
        gap: bool,
    },
    Digits,
    /// Digits and then spaces.
    Number,
    /// Digits and then `.` or `)`.
    Point,
    /// The sign of an item, and then spaces.
    Item,
    /// One or two signs of a fence.
    Ticks(char, usize),
    Label {
        length: usize,
        escaped: bool,
        blank: bool,
    },
    LabelEnd,
    /// A heading, a row, a fence or a definition: nothing of it goes out before the line is complete.
    Held,
    /// The text of a paragraph.
    Text,
}

impl Default for Front {
    fn default() -> Self {
        Self {
            state: State::Start,
            starts: Starts::No,
            inside: false,
            separator: true,
            half_end: false,
        }
    }
}

impl Front {
    /// Whether the line has only spaces until now.
    pub(super) fn is_blank(&self) -> bool {
        self.state == State::Start && !self.inside
    }

    /// Whether the line has the full sign of a heading, a quote or a list item. The lines before it can still make
    /// it a line of code or of text, but no later character changes what it is.
    pub(super) fn starts(&self) -> bool {
        self.starts == Starts::Yes
    }

    /// Whether the line ends in the text of a paragraph, so that a part of it can go out.
    pub(super) fn is_text(&self) -> bool {
        self.state == State::Text
    }

    /// Whether the line can still be the separator of a table.
    pub(super) fn can_separate(&self) -> bool {
        self.separator
    }

    pub(super) fn feed(&mut self, text: &str) {
        for char in text.chars() {
            if matches!(self.state, State::Text | State::Held) && !self.separator {
                return;
            }
            if char == '\r' {
                self.half_end = true;
                continue;
            }
            if self.half_end {
                self.half_end = false;
                self.separator = false;
                self.state = self.next('\r');
            }
            self.separator &= matches!(char, '|' | ':' | '-' | ' ' | '\t');
            self.state = self.next(char);
        }
    }

    fn next(&mut self, char: char) -> State {
        let space = matches!(char, ' ' | '\t');
        match self.state {
            // A line with only spaces and `\r` is blank.
            State::Start if space || char == '\r' => State::Start,
            State::Start => self.first(char),
            State::Hashes(count) if char == '#' => State::Hashes(count + 1),
            State::Hashes(1..=6) if space => {
                self.starts = Starts::Yes;
                State::Held
            }
            State::Sign('-' | '*' | '+') | State::Point if space => {
                if self.starts == Starts::No {
                    self.starts = Starts::Perhaps;
                }
                State::Item
            }
            State::Signs { gap: true } if char == '\r' => State::Signs { gap: true },
            State::Hashes(_) | State::Sign(_) | State::Signs { .. } if space => {
                State::Signs { gap: true }
            }
            State::Sign(_) | State::Signs { .. } if is_sign(char) => State::Signs { gap: false },
            // The signs before this can be the signs of items: `- - text`.
            State::Signs { gap } => {
                if self.starts == Starts::Perhaps {
                    self.starts = Starts::Yes;
                }
                if gap { self.first(char) } else { State::Text }
            }
            State::Digits if char.is_ascii_digit() => State::Digits,
            State::Digits if matches!(char, '.' | ')') => State::Point,
            State::Digits | State::Number if space => State::Number,
            State::Item if space || char == '\r' => State::Item,
            State::Item if matches!(char, '-' | '*' | '_') => State::Signs { gap: false },
            State::Item => {
                self.starts = Starts::Yes;
                self.inside = true;
                self.first(char)
            }
            State::Ticks(sign, count) if char == sign => {
                if count == 2 {
                    State::Held
                } else {
                    State::Ticks(sign, count + 1)
                }
            }
            State::Label {
                length,
                escaped,
                blank,
            } => match char {
                _ if length == LABEL && char != ']' => State::Text,
                ']' if !escaped && !blank => State::LabelEnd,
                '[' | ']' if !escaped => State::Text,
                _ => State::Label {
                    length: length + 1,
                    escaped: !escaped && char == '\\',
                    blank: blank && space,
                },
            },
            State::LabelEnd if char == ':' => State::Held,
            State::Held => State::Held,
            State::Hashes(_)
            | State::Sign(_)
            | State::Digits
            | State::Number
            | State::Point
            | State::Ticks(..)
            | State::LabelEnd
            | State::Text => State::Text,
        }
    }

    /// The first character of the text, or of the text after a sign.
    fn first(&mut self, char: char) -> State {
        match char {
            '#' => State::Hashes(1),
            '>' => {
                self.starts = Starts::Yes;
                self.inside = true;
                State::Start
            }
            '`' | '~' => State::Ticks(char, 1),
            '|' => State::Held,
            '[' if !self.inside => State::Label {
                length: 0,
                escaped: false,
                blank: true,
            },
            _ if is_sign(char) => State::Sign(char),
            _ if char.is_ascii_digit() => State::Digits,
            _ => State::Text,
        }
    }
}

fn is_sign(char: char) -> bool {
    matches!(char, '#' | '-' | '*' | '_' | '+' | '=')
}
