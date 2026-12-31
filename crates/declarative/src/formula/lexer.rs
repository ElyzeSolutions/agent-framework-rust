//! Cuts a formula into words, numbers, texts and symbols, one at a time.
//!
//! One at a time, because only the parser knows if a `}` ends a record or a formula inside of a text.

use super::error::FormulaError;
use crate::value::Number;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Token {
    End,
    Number(Number),
    Text(String),
    /// `$"`: the text follows with [`Lexer::template_text`].
    Template,
    Word(String),
    /// A name in single quotes. It is never a word of the language.
    QuotedName(String),
    Symbol(&'static str),
}

/// Longer symbols come before their own beginning.
const SYMBOLS: [&str; 27] = [
    "&&", "||", "<>", "<=", ">=", "=", "<", ">", "&", "+", "-", "*", "/", "^", "%", "!", ".", ",",
    ":", "(", ")", "[", "]", "{", "}", ";", "@",
];

pub(super) struct Lexer<'a> {
    text: &'a str,
    /// The byte after the last token.
    pub at: usize,
}

impl<'a> Lexer<'a> {
    pub(super) const fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn rest(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or_default()
    }

    /// Moves over the characters at the front that fit, and gives them.
    fn take(&mut self, fits: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|c| !fits(c)).unwrap_or(rest.len());
        self.at += end;
        rest.get(..end).unwrap_or_default()
    }

    fn skip(&mut self, text: &str) -> bool {
        let is_there = self.rest().starts_with(text);
        if is_there {
            self.at += text.len();
        }
        is_there
    }

    /// Moves over spaces and comments.
    fn skip_blanks(&mut self) -> Result<(), FormulaError> {
        loop {
            self.take(char::is_whitespace);
            let start = self.at;
            if self.skip("//") {
                self.take(|c| !matches!(c, '\n' | '\r'));
            } else if self.skip("/*") {
                let Some(end) = self.rest().find("*/") else {
                    return Err(FormulaError::syntax(start, "The comment has no end"));
                };
                self.at += end + 2;
            } else {
                return Ok(());
            }
        }
    }

    /// The next token and the byte where it starts.
    pub(super) fn next(&mut self) -> Result<(Token, usize), FormulaError> {
        self.skip_blanks()?;
        let start = self.at;
        let rest = self.rest();
        let Some(first) = rest.chars().next() else {
            return Ok((Token::End, start));
        };
        let is_point_number =
            first == '.' && rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
        let token = if first.is_ascii_digit() || is_point_number {
            self.number(start)?
        } else if first.is_alphabetic() || first == '_' {
            Token::Word(self.take(|c| c.is_alphanumeric() || c == '_').to_owned())
        } else if self.skip("$\"") {
            Token::Template
        } else if self.skip("\"") {
            Token::Text(self.quoted('"', start)?)
        } else if self.skip("'") {
            Token::QuotedName(self.quoted('\'', start)?)
        } else {
            let symbol = SYMBOLS.into_iter().find(|symbol| self.skip(symbol));
            Token::Symbol(symbol.ok_or_else(|| {
                FormulaError::syntax(
                    start,
                    format!("The character '{first}' has no meaning here"),
                )
            })?)
        };
        Ok((token, start))
    }

    fn number(&mut self, start: usize) -> Result<Token, FormulaError> {
        let is_digit = |c: char| c.is_ascii_digit();
        self.take(is_digit);
        let rest = self.rest().as_bytes();
        if rest.first() == Some(&b'.') && rest.get(1).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
            self.take(is_digit);
        }
        let before = self.at;
        if self.skip("e") || self.skip("E") {
            let _ = self.skip("-") || self.skip("+");
            if self.take(is_digit).is_empty() {
                // `2em` is a number and a word, and the parser refuses that.
                self.at = before;
            }
        }
        let digits = self.text.get(start..self.at).unwrap_or_default();
        Number::parse(digits)
            .map(Token::Number)
            .ok_or_else(|| FormulaError::syntax(start, "The number is too large"))
    }

    /// The text up to the quote. A double quote mark inside is one mark.
    fn quoted(&mut self, quote: char, start: usize) -> Result<String, FormulaError> {
        let mut text = String::new();
        loop {
            text.push_str(self.take(|c| c != quote));
            if self.rest().is_empty() {
                return Err(FormulaError::syntax(
                    start,
                    "The quotation mark has no partner",
                ));
            }
            self.at += quote.len_utf8();
            if !self.rest().starts_with(quote) {
                return Ok(text);
            }
            self.at += quote.len_utf8();
            text.push(quote);
        }
    }

    /// The text of a template up to its end or up to a formula. True: a formula follows.
    pub(super) fn template_text(&mut self) -> Result<(String, bool), FormulaError> {
        let start = self.at;
        let mut text = String::new();
        loop {
            text.push_str(self.take(|c| !matches!(c, '"' | '{' | '}')));
            let mark = self.at;
            let doubled = [("\"\"", '"'), ("{{", '{'), ("}}", '}')];
            if let Some((_, c)) = doubled.into_iter().find(|(two, _)| self.skip(two)) {
                text.push(c);
            } else if self.skip("\"") {
                return Ok((text, false));
            } else if self.skip("{") {
                return Ok((text, true));
            } else if self.skip("}") {
                return Err(FormulaError::syntax(
                    mark,
                    "The '}' has no partner. Write '}}' for the character",
                ));
            } else {
                return Err(FormulaError::syntax(
                    start,
                    "The quotation mark has no partner",
                ));
            }
        }
    }
}
