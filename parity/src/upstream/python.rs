//! Finds the tests in a Python source file.
//!
//! It follows the rules of pytest: a function whose name starts with `test`, at the top level or in classes whose names start
//! with `Test`. A function inside another function is a helper.

use super::cursor::Cursor;

/// One logical line. Continued lines are joined, strings and comments are gone.
struct Line {
    indent: usize,
    code: String,
}

enum Kind {
    Class(String),
    Function,
}

struct Block {
    indent: usize,
    kind: Kind,
}

/// Returns the names of the tests in their order, a class before its method: `TestX::test_y`.
pub fn tests(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    for Line { indent, code } in lines(source) {
        while blocks.last().is_some_and(|block| block.indent >= indent) {
            blocks.pop();
        }
        let code = code.strip_prefix("async ").unwrap_or(&code).trim_start();
        let kind = if let Some(name) = declared(code, "def ") {
            if name.starts_with("test") {
                found.extend(test_name(&blocks, &name));
            }
            Kind::Function
        } else if let Some(name) = declared(code, "class ") {
            Kind::Class(name)
        } else {
            continue;
        };
        blocks.push(Block { indent, kind });
    }
    found
}

fn declared(code: &str, keyword: &str) -> Option<String> {
    let rest = code.strip_prefix(keyword)?;
    Some(Cursor::new(rest.trim_start()).word())
}

/// Returns nothing when pytest does not collect a function in these blocks.
fn test_name(blocks: &[Block], function: &str) -> Option<String> {
    let mut name = String::new();
    for block in blocks {
        match &block.kind {
            Kind::Class(class) if class.starts_with("Test") => {
                name.push_str(class);
                name.push_str("::");
            }
            Kind::Class(_) | Kind::Function => return None,
        }
    }
    Some(name + function)
}

fn lines(source: &str) -> Vec<Line> {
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
