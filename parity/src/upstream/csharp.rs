//! Finds the tests in a C# source file: the methods with an attribute such as `[Fact]` or `[Theory]`.

use super::csharp_tokens::{Token, tokens};
use super::{Doubt, Found};

/// The words that can stand before the return type of a method.
const MODIFIERS: &[&str] = &[
    "async",
    "extern",
    "internal",
    "new",
    "override",
    "partial",
    "private",
    "protected",
    "public",
    "readonly",
    "sealed",
    "static",
    "unsafe",
    "virtual",
];

#[derive(Clone, PartialEq)]
enum Scope {
    Namespace,
    Type(String),
    /// A method, a property or an initializer. Nothing in it declares a test.
    Body,
}

/// What the attributes say about the next method. A test wins.
#[derive(Clone, Default, PartialEq, PartialOrd)]
enum Attribute {
    #[default]
    Other,
    /// `[FactIfConfigured]`: the name does not have the usual end.
    Unclear(String),
    Test,
}

/// What is known at one position. `#else` goes back to the state at its `#if`, because both parts can open the same brace.
#[derive(Clone, Default)]
struct State {
    scopes: Vec<Scope>,
    /// The scope that the next `{` opens.
    next: Option<Scope>,
    /// The last word was `class`, `struct`, `record` or `interface`.
    names_type: bool,
    /// Nothing but attributes since the last member.
    inside_member: bool,
    attribute: Attribute,
    last_word: Option<String>,
    /// How many `<` and `(` of a type are open.
    depth: usize,
}

/// Returns the names of the tests in their order, a class before its method: `ClassTests::Method`.
pub fn tests(source: &str) -> Found {
    let mut found = Found::default();
    let mut state = State::default();
    let mut conditions: Vec<State> = Vec::new();
    let mut tokens = tokens(source).into_iter();
    while let Some(token) = tokens.next() {
        match token {
            Token::If => conditions.push(state.clone()),
            Token::Else => {
                if let Some(before) = conditions.last() {
                    state = before.clone();
                }
            }
            Token::EndIf => {
                conditions.pop();
            }
            Token::Mark('{') => {
                let scope = state.next.take().unwrap_or(Scope::Body);
                state.scopes.push(scope);
                state.end_member();
            }
            Token::Mark('}') => {
                state.scopes.pop();
                state.end_member();
            }
            _ if state.scopes.contains(&Scope::Body) => {}
            Token::Mark('[') if !state.inside_member => {
                let attribute = attribute(&mut tokens);
                if attribute > state.attribute {
                    state.attribute = attribute;
                }
            }
            Token::Mark(mark) => state.mark(mark, &mut found),
            Token::Word(word) => state.word(word),
        }
    }
    found
}

impl State {
    fn end_member(&mut self) {
        let scopes = std::mem::take(&mut self.scopes);
        *self = Self {
            scopes,
            ..Self::default()
        };
    }

    fn word(&mut self, word: String) {
        self.inside_member = true;
        let is_type = matches!(word.as_str(), "class" | "struct" | "record" | "interface");
        if self.next.is_none() {
            if word == "namespace" {
                self.next = Some(Scope::Namespace);
            } else if self.names_type && !is_type && word != "where" {
                self.next = Some(Scope::Type(word.clone()));
            }
        }
        self.names_type = is_type;
        if self.depth == 0 {
            self.last_word = Some(word);
        }
    }

    fn mark(&mut self, mark: char, found: &mut Found) {
        self.inside_member = true;
        self.names_type = false;
        match mark {
            ';' => self.end_member(),
            '<' => self.depth += 1,
            '(' => {
                if self.depth == 0 {
                    self.method(found);
                }
                self.depth += 1;
            }
            '>' | ')' => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
    }

    /// Adds the method before `(` when its attributes make it a test.
    fn method(&mut self, found: &mut Found) {
        let name = self.last_word.as_deref();
        let Some(name) = name.filter(|name| !MODIFIERS.contains(name)) else {
            // The return type is a tuple: `public (int, int) Method()`.
            return;
        };
        let name = self.path(name);
        match std::mem::take(&mut self.attribute) {
            Attribute::Test => found.tests.push(name),
            Attribute::Unclear(attribute) => found.doubts.push(Doubt {
                name,
                reason: format!("it has the attribute `{attribute}`"),
            }),
            Attribute::Other => {}
        }
    }

    fn path(&self, method: &str) -> String {
        let types = self.scopes.iter().filter_map(|scope| match scope {
            Scope::Type(name) => Some(name.as_str()),
            Scope::Namespace | Scope::Body => None,
        });
        types.chain([method]).collect::<Vec<_>>().join("::")
    }
}

/// Reads to the end of `[A, B(...)]`.
fn attribute(tokens: &mut impl Iterator<Item = Token>) -> Attribute {
    let mut depth = 1;
    let mut found = Attribute::Other;
    let mut name = String::new();
    for token in tokens {
        match token {
            Token::Word(word) if depth == 1 => name = word,
            Token::Mark(mark) => {
                if depth == 1 && matches!(mark, '(' | ',' | ']') {
                    let next = meaning(&std::mem::take(&mut name));
                    if next > found {
                        found = next;
                    }
                }
                match mark {
                    '[' | '(' => depth += 1,
                    ']' | ')' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    found
}

fn meaning(attribute: &str) -> Attribute {
    let name = attribute.strip_suffix("Attribute").unwrap_or(attribute);
    let is_word = |word: &str| {
        // `Factory` is another word.
        let mut ends = name.split(word).skip(1);
        ends.any(|rest| !rest.starts_with(char::is_lowercase))
    };
    if name.ends_with("Fact") || name.ends_with("Theory") {
        Attribute::Test
    } else if is_word("Fact") || is_word("Theory") {
        Attribute::Unclear(attribute.to_owned())
    } else {
        Attribute::Other
    }
}
