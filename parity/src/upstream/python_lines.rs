//! Splits a Python source file into logical lines.

use super::cursor::Cursor;

/// One logical line. Continued lines are joined, strings and comments are gone.
pub struct Line {
    pub indent: usize,
    pub code: String,
}

pub fn lines(source: &str) -> Vec<Line> {
    let mut text = Cursor::new(source);
    let mut found = Vec::new();
    let mut indent = 0;
    let mut code = String::new();
    let mut brackets = 0_usize;
    while let Some(next) = text.bump() {
        match next {
            '#' => text.skip_line(),
            '"' | '\'' => {
                skip_string(&mut text, next);
                code.push('"');
            }
            '\\' => text.skip(1),
            '\n' if brackets == 0 => {
                if !code.is_empty() {
                    let code = std::mem::take(&mut code);
                    found.push(Line { indent, code });
                }
                indent = 0;
            }
            _ if next.is_whitespace() => {
                if code.is_empty() {
                    indent += 1;
                } else {
                    code.push(' ');
                }
            }
            _ => {
                match next {
                    '(' | '[' | '{' => brackets += 1,
                    ')' | ']' | '}' => brackets = brackets.saturating_sub(1),
                    _ => {}
                }
                code.push(next);
            }
        }
    }
    if !code.is_empty() {
        found.push(Line { indent, code });
    }
    found
}

/// Skips the rest of a string. The first quote is already gone.
fn skip_string(text: &mut Cursor, quote: char) {
    let triple = text.run(quote) >= 2;
    if triple {
        text.skip(2);
    }
    while let Some(next) = text.bump() {
        if next == '\\' {
            text.skip(1);
        } else if next == quote && !triple {
            return;
        } else if next == quote && text.run(quote) >= 2 {
            text.skip(2);
            return;
        }
    }
}
