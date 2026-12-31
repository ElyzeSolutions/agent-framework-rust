//! A small reader of the filter language, so that the tests see what a filter finds and not only its text.

use serde_json::Value;

/// A part of a filter.
#[derive(Debug, Clone)]
pub enum Expression {
    And(Vec<Expression>),
    Or(Vec<Expression>),
    Not(Box<Expression>),
    Always(bool),
    Compare(String, String, Value),
    /// One item of the list has this value.
    Any(String, Box<Expression>),
    /// One word of the text is in the field.
    Match(String, String),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Text(String),
    Word(String),
    Sign(char),
}

fn tokens(filter: &str) -> Result<Vec<Token>, String> {
    let mut letters = filter.chars().peekable();
    let mut tokens = Vec::new();
    while let Some(letter) = letters.next() {
        match letter {
            ' ' => {}
            '(' | ')' | ',' | ':' | '/' => tokens.push(Token::Sign(letter)),
            '\'' => {
                let mut text = String::new();
                loop {
                    match letters.next() {
                        Some('\'') if letters.peek() == Some(&'\'') => {
                            letters.next();
                            text.push('\'');
                        }
                        Some('\'') => break,
                        Some(letter) => text.push(letter),
                        None => return Err("a text has no end".to_owned()),
                    }
                }
                tokens.push(Token::Text(text));
            }
            _ => {
                let mut word = letter.to_string();
                while let Some(letter) = letters
                    .next_if(|letter| letter.is_ascii_alphanumeric() || "_.-+".contains(*letter))
                {
                    word.push(letter);
                }
                tokens.push(Token::Word(word));
            }
        }
    }
    Ok(tokens)
}

struct Reader {
    tokens: Vec<Token>,
    place: usize,
}

pub fn parse(filter: &str) -> Result<Expression, String> {
    let mut reader = Reader {
        tokens: tokens(filter)?,
        place: 0,
    };
    let expression = reader.either()?;
    match reader.next() {
        None => Ok(expression),
        Some(token) => Err(format!("{token:?} is too much")),
    }
}

impl Reader {
    fn next(&mut self) -> Option<Token> {
        self.place += 1;
        self.tokens.get(self.place - 1).cloned()
    }

    fn take(&mut self, wanted: &Token) -> bool {
        let is_next = self.tokens.get(self.place) == Some(wanted);
        self.place += usize::from(is_next);
        is_next
    }

    fn word(&mut self, word: &str) -> bool {
        self.take(&Token::Word(word.to_owned()))
    }

    fn sign(&mut self, sign: char) -> Result<(), String> {
        if self.take(&Token::Sign(sign)) {
            return Ok(());
        }
        Err(format!("{sign} is missing"))
    }

    fn either(&mut self) -> Result<Expression, String> {
        let mut parts = vec![self.both()?];
        while self.word("or") {
            parts.push(self.both()?);
        }
        Ok(Expression::Or(parts))
    }

    fn both(&mut self) -> Result<Expression, String> {
        let mut parts = vec![self.one()?];
        while self.word("and") {
            parts.push(self.one()?);
        }
        Ok(Expression::And(parts))
    }

    fn text(&mut self) -> Result<String, String> {
        match self.next() {
            Some(Token::Text(text)) => Ok(text),
            other => Err(format!("{other:?} is not a text")),
        }
    }

    fn one(&mut self) -> Result<Expression, String> {
        if self.word("not") {
            return Ok(Expression::Not(Box::new(self.one()?)));
        }
        match self.next() {
            Some(Token::Sign('(')) => {
                let inner = self.either()?;
                self.sign(')')?;
                Ok(inner)
            }
            Some(Token::Word(word)) if word == "true" || word == "false" => {
                Ok(Expression::Always(word == "true"))
            }
            Some(Token::Word(word)) if word == "search.ismatch" => {
                self.sign('(')?;
                let text = self.text()?;
                self.sign(',')?;
                let field = self.text()?;
                for wanted in ["simple", "any"] {
                    self.sign(',')?;
                    if self.text()? != wanted {
                        return Err("another mode".to_owned());
                    }
                }
                self.sign(')')?;
                Ok(Expression::Match(field, text))
            }
            Some(Token::Word(name)) => self.field(name),
            other => Err(format!("{other:?} is not a condition")),
        }
    }

    fn field(&mut self, name: String) -> Result<Expression, String> {
        if self.take(&Token::Sign('/')) {
            if !self.word("any") {
                return Err("only any".to_owned());
            }
            self.sign('(')?;
            if !self.word("v") {
                return Err("only v".to_owned());
            }
            self.sign(':')?;
            let inner = self.either()?;
            self.sign(')')?;
            return Ok(Expression::Any(name, Box::new(inner)));
        }
        let Some(Token::Word(operator)) = self.next() else {
            return Err("an operator is missing".to_owned());
        };
        if !["eq", "ne", "gt", "ge", "lt", "le"].contains(&operator.as_str()) {
            return Err(format!("{operator} is not an operator"));
        }
        let value = match self.next() {
            Some(Token::Text(text)) => Value::String(text),
            Some(Token::Word(word)) => {
                serde_json::from_str(&word).map_err(|_| format!("{word} is not a value"))?
            }
            other => return Err(format!("{other:?} is not a value")),
        };
        Ok(Expression::Compare(name, operator, value))
    }
}

pub fn words(text: &str) -> Vec<String> {
    let words = text.split(|letter: char| !letter.is_alphanumeric());
    words
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

impl Expression {
    /// The fields that the filter compares.
    pub fn fields(&self) -> Vec<&str> {
        match self {
            Self::And(parts) | Self::Or(parts) => parts.iter().flat_map(Self::fields).collect(),
            Self::Not(part) => part.fields(),
            Self::Compare(name, ..) | Self::Any(name, _) => vec![name],
            Self::Always(_) | Self::Match(..) => Vec::new(),
        }
    }

    pub fn fits(&self, document: &Value) -> bool {
        match self {
            Self::And(parts) => parts.iter().all(|part| part.fits(document)),
            Self::Or(parts) => parts.iter().any(|part| part.fits(document)),
            Self::Not(part) => !part.fits(document),
            Self::Always(value) => *value,
            Self::Compare(name, operator, value) => compare(&document[name], operator, value),
            Self::Any(name, inner) => {
                let items = document[name].as_array().into_iter().flatten();
                items
                    .clone()
                    .any(|item| inner.fits(&serde_json::json!({ "v": item })))
            }
            Self::Match(name, text) => {
                let there = words(document[name].as_str().unwrap_or_default());
                words(text).iter().any(|word| there.contains(word))
            }
        }
    }
}

fn compare(found: &Value, operator: &str, value: &Value) -> bool {
    let numbers = found.as_f64().zip(value.as_f64());
    let is_equal = numbers.map_or(found == value, |(found, value)| {
        found.total_cmp(&value).is_eq()
    });
    match operator {
        "eq" => is_equal,
        "ne" => !is_equal,
        operator => numbers.is_some_and(|(found, value)| match operator {
            "gt" => found > value,
            "ge" => found >= value,
            "lt" => found < value,
            _ => found <= value,
        }),
    }
}
