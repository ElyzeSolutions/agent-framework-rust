//! Finds the tests in a C# source file: the methods with an attribute such as `[Fact]` or `[Theory]`.

use super::csharp_tokens::{Token, tokens};

#[derive(Clone, PartialEq)]
enum Scope {
    Namespace,
    Type(String),
    /// A method, a property or an initializer. Nothing in it declares a test.
    Body,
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
    is_test: bool,
    last_word: Option<String>,
    angles: usize,
}

/// Returns the names of the tests in their order, a class before its method: `ClassTests::Method`.
pub fn tests(source: &str) -> Vec<String> {
    let mut found = Vec::new();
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
                state.is_test |= attributes_have_test(&mut tokens);
            }
            Token::Mark(mark) => found.extend(state.mark(mark)),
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
        if self.angles == 0 {
            self.last_word = Some(word);
        }
    }

    /// Returns a test when the mark opens the parameters of its method.
    fn mark(&mut self, mark: char) -> Option<String> {
        self.inside_member = true;
        self.names_type = false;
        match mark {
            ';' => self.end_member(),
            '<' => self.angles += 1,
            '>' => self.angles = self.angles.saturating_sub(1),
            '(' if self.is_test && self.angles == 0 => {
                self.is_test = false;
                let types = self.scopes.iter().filter_map(|scope| match scope {
                    Scope::Type(name) => Some(name.as_str()),
                    Scope::Namespace | Scope::Body => None,
                });
                let method = self.last_word.as_deref()?;
                return Some(types.chain([method]).collect::<Vec<_>>().join("::"));
            }
            _ => {}
        }
        None
    }
}

/// Reads to the end of `[A, B(...)]`.
fn attributes_have_test(tokens: &mut impl Iterator<Item = Token>) -> bool {
    let mut depth = 1;
    let mut has_test = false;
    let mut name = String::new();
    for token in tokens {
        match token {
            Token::Word(word) if depth == 1 => name = word,
            Token::Mark(mark) => {
                if depth == 1 && matches!(mark, '(' | ',' | ']') {
                    let name = std::mem::take(&mut name);
                    let name = name.strip_suffix("Attribute").unwrap_or(&name);
                    has_test |= name.ends_with("Fact") || name.ends_with("Theory");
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
    has_test
}
