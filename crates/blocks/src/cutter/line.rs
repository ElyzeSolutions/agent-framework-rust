//! One line: its indentation, and the signs that need no other line.

/// Whether a line has only spaces.
pub(super) fn is_blank(line: &str) -> bool {
    line.bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

/// One to six `#`, and then a space or the end of the line.
pub(super) fn is_heading(text: &str) -> bool {
    let rest = text.trim_start_matches('#');
    (1..=6).contains(&(text.len() - rest.len()))
        && (rest.is_empty() || rest.starts_with([' ', '\t']))
}

/// Three or more of the same sign, and nothing else than spaces.
pub(super) fn is_rule(text: &str) -> bool {
    let Some(sign @ ('-' | '*' | '_')) = text.chars().next() else {
        return false;
    };
    let mut count = 0_usize;
    for char in text.chars() {
        if char == sign {
            count += 1;
        } else if !matches!(char, ' ' | '\t') {
            return false;
        }
    }
    count >= 3
}

/// Only `-` or only `=`. After the text of a paragraph, this makes a heading of the paragraph.
pub(super) fn is_underline(text: &str) -> bool {
    let text = text.trim_end_matches([' ', '\t']);
    !text.is_empty()
        && (text.bytes().all(|byte| byte == b'-') || text.bytes().all(|byte| byte == b'='))
}

/// The label of `[label]:` at the start of a line. A label has at most 999 characters.
pub(super) fn definition(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('[')?;
    let mut escaped = false;
    for (at, char) in inner.char_indices().take(LABEL + 1) {
        match char {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => return None,
            ']' => {
                let label = inner.get(..at)?;
                return (inner.get(at..)?.starts_with("]:") && !is_blank(label)).then_some(label);
            }
            _ => {}
        }
    }
    None
}

/// The longest label.
pub(super) const LABEL: usize = 999;

/// A place in a line. It counts columns, because a tab fills up to the next column that 4 divides.
pub(super) struct Cursor<'a> {
    rest: &'a str,
    /// The place in bytes.
    at: usize,
    column: usize,
    /// The columns of a tab that nobody used yet.
    spare: usize,
}

impl<'a> Cursor<'a> {
    pub(super) fn new(line: &'a str) -> Self {
        Self {
            rest: line,
            at: 0,
            column: 0,
            spare: 0,
        }
    }

    /// The columns before the text.
    pub(super) fn indent(&self) -> usize {
        let mut column = self.column;
        for byte in self.rest.bytes() {
            match byte {
                b' ' => column += 1,
                b'\t' => column += 4 - column % 4,
                _ => break,
            }
        }
        column - self.column + self.spare
    }

    /// The text after the indentation.
    pub(super) fn text(&self) -> &'a str {
        self.rest.trim_start_matches([' ', '\t'])
    }

    /// Where [`Self::text`] starts in the line, in bytes.
    pub(super) fn text_at(&self) -> usize {
        self.at + (self.rest.len() - self.text().len())
    }

    /// Goes over columns of the indentation.
    pub(super) fn skip(&mut self, mut columns: usize) {
        while columns > 0 {
            if self.spare > 0 {
                let used = self.spare.min(columns);
                self.spare -= used;
                columns -= used;
                continue;
            }
            match self.rest.bytes().next() {
                Some(b' ') => {
                    self.column += 1;
                    columns -= 1;
                }
                Some(b'\t') => {
                    self.spare = 4 - self.column % 4;
                    self.column += self.spare;
                }
                _ => return,
            }
            self.forward(1);
        }
    }

    /// Goes over the indentation and a marker of `length` ASCII characters after it.
    pub(super) fn skip_marker(&mut self, length: usize) {
        self.skip(self.indent());
        self.forward(length);
        self.column += length;
    }

    fn forward(&mut self, bytes: usize) {
        self.rest = self.rest.get(bytes..).unwrap_or_default();
        self.at += bytes;
    }
}
