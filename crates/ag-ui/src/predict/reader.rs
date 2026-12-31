//! Reads the arguments of a call while they arrive.

use agent_framework_core::types::JsonMap;

/// Goes on where it stopped, so a long text costs its length and not its square.
#[derive(Debug, Default)]
pub(super) struct ArgumentReader {
    all: String,
    depth: usize,
    /// Inside a string: what it is and which letters it has.
    string: Option<StringPart>,
    /// The name of the argument whose value comes now.
    name: Option<String>,
    /// The last argument with a text, and what it has until now.
    text: Option<(String, String)>,
    is_done: bool,
}

#[derive(Debug)]
struct StringPart {
    kind: StringKind,
    escape: Escape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StringKind {
    /// The name of an argument.
    Name,
    /// The value of an argument.
    Value,
    /// Something inside of a value.
    Inner,
}

/// A piece can end in the middle of an escape. Then the letter comes with the next piece.
#[derive(Debug, Default)]
enum Escape {
    #[default]
    None,
    /// After `\`.
    Open,
    /// After `\u`: the digits, and the first half of a letter that has two.
    Code { digits: String, high: Option<u32> },
    /// After the first half of a letter that has two.
    Half(u32),
    /// After `\` behind such a half.
    HalfOpen(u32),
}

impl ArgumentReader {
    /// Reads a piece. Gives the arguments when they are complete.
    pub(super) fn read(&mut self, piece: &str) -> Option<JsonMap> {
        if self.is_done {
            return None;
        }
        self.all.push_str(piece);
        for letter in piece.chars() {
            self.step(letter);
        }
        self.is_done
            .then(|| serde_json::from_str(&self.all).ok())
            .flatten()
    }

    /// The argument that has a text and came last, with its letters until now.
    pub(super) fn text(&self) -> Option<(&str, &str)> {
        self.text
            .as_ref()
            .map(|(name, text)| (name.as_str(), text.as_str()))
    }

    fn step(&mut self, letter: char) {
        if let Some(mut string) = self.string.take() {
            if letter == '"' && matches!(string.escape, Escape::None | Escape::Half(_)) {
                return;
            }
            let decoded = string.escape.read(letter);
            let target = match string.kind {
                StringKind::Name => self.name.as_mut(),
                StringKind::Value => self.text.as_mut().map(|(_, text)| text),
                StringKind::Inner => None,
            };
            if let Some(target) = target {
                target.extend(decoded.into_iter().flatten());
            }
            self.string = Some(string);
            return;
        }
        match letter {
            '{' | '[' => self.depth += 1,
            '}' | ']' => {
                self.depth = self.depth.saturating_sub(1);
                self.is_done = self.depth == 0;
            }
            ',' if self.depth == 1 => self.name = None,
            '"' => {
                let kind = match &self.name {
                    _ if self.depth != 1 => StringKind::Inner,
                    None => StringKind::Name,
                    Some(_) => StringKind::Value,
                };
                match kind {
                    StringKind::Name => self.name = Some(String::new()),
                    StringKind::Value => {
                        let name = self.name.clone().unwrap_or_default();
                        self.text = Some((name, String::new()));
                    }
                    StringKind::Inner => {}
                }
                self.string = Some(StringPart {
                    kind,
                    escape: Escape::None,
                });
            }
            _ => {}
        }
    }
}

impl Escape {
    /// Reads one letter inside of a string. Gives up to two letters of the text.
    fn read(&mut self, letter: char) -> [Option<char>; 2] {
        const BROKEN: char = char::REPLACEMENT_CHARACTER;
        match std::mem::take(self) {
            Self::None if letter == '\\' => *self = Self::Open,
            Self::None => return [Some(letter), None],
            Self::Half(high) if letter == '\\' => *self = Self::HalfOpen(high),
            Self::Half(_) => return [Some(BROKEN), Some(letter)],
            Self::Open if letter == 'u' => *self = Self::code(None),
            Self::HalfOpen(high) if letter == 'u' => *self = Self::code(Some(high)),
            Self::Open => return [Some(simple(letter)), None],
            Self::HalfOpen(_) => return [Some(BROKEN), Some(simple(letter))],
            Self::Code { mut digits, high } => {
                digits.push(letter);
                if digits.len() < 4 {
                    *self = Self::Code { digits, high };
                    return [None, None];
                }
                let code = u32::from_str_radix(&digits, 16).unwrap_or(u32::from(BROKEN));
                return self.whole(code, high);
            }
        }
        [None, None]
    }

    fn code(high: Option<u32>) -> Self {
        Self::Code {
            digits: String::new(),
            high,
        }
    }

    /// The letter of a complete `\uXXXX`. A letter outside of the first 65,536 has two of them (UTF-16).
    fn whole(&mut self, code: u32, high: Option<u32>) -> [Option<char>; 2] {
        let letter = |code| Some(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
        match (high, code) {
            (Some(high), 0xDC00..=0xDFFF) => {
                let code = 0x10000 + ((high - 0xD800) << 10) + (code - 0xDC00);
                [letter(code), None]
            }
            (_, 0xD800..=0xDBFF) => {
                *self = Self::Half(code);
                [high.map(|_| char::REPLACEMENT_CHARACTER), None]
            }
            (high, code) => {
                let broken = high.map(|_| char::REPLACEMENT_CHARACTER);
                match broken {
                    Some(_) => [broken, letter(code)],
                    None => [letter(code), None],
                }
            }
        }
    }
}

fn simple(letter: char) -> char {
    match letter {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        'b' => '\u{8}',
        'f' => '\u{c}',
        other => other,
    }
}
