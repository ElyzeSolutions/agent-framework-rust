//! Splits a C# source file into the few tokens that the search for tests needs.

use super::cursor::Cursor;

/// A part of the source. Strings, characters and comments are gone.
pub enum Token {
    Word(String),
    Mark(char),
    /// `#if`
    If,
    /// `#else` and `#elif`
    Else,
    /// `#endif`
    EndIf,
}

pub fn tokens(source: &str) -> Vec<Token> {
    let mut text = Cursor::new(source);
    let mut found = Vec::new();
    let mut line_start = true;
    while let Some(next) = text.peek(0) {
        if next.is_whitespace() {
            line_start |= next == '\n';
            text.skip(1);
        } else if skip_comment(&mut text) || skip_literal(&mut text) {
            line_start = false;
        } else if next == '#' && line_start {
            text.skip(1);
            found.extend(directive(&mut text));
        } else {
            line_start = false;
            let word = text.word();
            if word.is_empty() {
                text.skip(1);
                found.push(Token::Mark(next));
            } else {
                found.push(Token::Word(word));
            }
        }
    }
    found
}

fn directive(text: &mut Cursor) -> Option<Token> {
    while text.peek(0) == Some(' ') {
        text.skip(1);
    }
    let name = text.word();
    text.skip_line();
    match name.as_str() {
        "if" => Some(Token::If),
        "else" | "elif" => Some(Token::Else),
        "endif" => Some(Token::EndIf),
        _ => None,
    }
}

fn skip_comment(text: &mut Cursor) -> bool {
    match (text.peek(0), text.peek(1)) {
        (Some('/'), Some('/')) => text.skip_line(),
        (Some('/'), Some('*')) => {
            text.skip(2);
            while text.peek(0).is_some() && (text.peek(0), text.peek(1)) != (Some('*'), Some('/')) {
                text.skip(1);
            }
            text.skip(2);
        }
        _ => return false,
    }
    true
}

/// Skips a character or a string in each form: `"a"`, `@"a"`, `$"a{b}"`, `"""a"""`.
fn skip_literal(text: &mut Cursor) -> bool {
    if text.peek(0) == Some('\'') {
        text.skip(1);
        skip_to_quote(text, '\'', false, false);
        return true;
    }
    let mut prefix = 0;
    let mut verbatim = false;
    let mut holes = false;
    while let Some(sign @ ('$' | '@')) = text.peek(prefix) {
        verbatim |= sign == '@';
        holes |= sign == '$';
        prefix += 1;
    }
    if text.peek(prefix) != Some('"') {
        return false;
    }
    text.skip(prefix);
    let quotes = text.run('"');
    if quotes >= 3 && !verbatim {
        text.skip(quotes);
        while text.peek(0).is_some() && text.run('"') < quotes {
            text.skip(1);
        }
        text.skip(text.run('"'));
    } else {
        text.skip(1);
        skip_to_quote(text, '"', verbatim, holes);
    }
    true
}

fn skip_to_quote(text: &mut Cursor, quote: char, verbatim: bool, holes: bool) {
    while let Some(next) = text.bump() {
        match next {
            '\\' if !verbatim => text.skip(1),
            '{' if holes && text.peek(0) == Some('{') => text.skip(1),
            '{' if holes => skip_hole(text),
            _ if next == quote => {
                if !verbatim || text.peek(0) != Some(quote) {
                    return;
                }
                text.skip(1);
            }
            _ => {}
        }
    }
}

/// Skips the code in `$"{code}"`, which can hold strings again.
fn skip_hole(text: &mut Cursor) {
    let mut depth = 1;
    while let Some(next) = text.peek(0) {
        if skip_literal(text) {
            continue;
        }
        text.skip(1);
        match next {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return;
        }
    }
}
