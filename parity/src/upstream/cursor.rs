//! A position in a source text.

/// Moves through the characters of a source text.
pub struct Cursor {
    chars: Vec<char>,
    position: usize,
}

impl Cursor {
    pub fn new(text: &str) -> Self {
        Self {
            chars: text.trim_start_matches('\u{feff}').chars().collect(),
            position: 0,
        }
    }

    /// The character `ahead` steps after the position.
    pub fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.position + ahead).copied()
    }

    pub fn bump(&mut self) -> Option<char> {
        let found = self.peek(0);
        self.position += 1;
        found
    }

    pub fn skip(&mut self, count: usize) {
        self.position += count;
    }

    /// How many times the character stands at the position without a gap.
    pub fn run(&self, wanted: char) -> usize {
        let rest = self.chars.iter().skip(self.position);
        rest.take_while(|found| **found == wanted).count()
    }

    /// Stops before the line break.
    pub fn skip_line(&mut self) {
        while self.peek(0).is_some_and(|found| found != '\n') {
            self.position += 1;
        }
    }

    /// Takes the letters, digits and underscores at the position.
    pub fn word(&mut self) -> String {
        let rest = self.chars.iter().skip(self.position);
        let word: String = rest
            .take_while(|found| found.is_alphanumeric() || **found == '_')
            .collect();
        self.position += word.chars().count();
        word
    }
}
