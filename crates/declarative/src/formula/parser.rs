//! Makes a syntax tree of a formula. A call of a function that does not exist is an error here, also in a part that never runs.

use super::error::{FormulaError, FormulaErrorKind};
use super::functions;
use super::lexer::{Lexer, Token};
use super::limits::FormulaLimits;
use super::syntax::{Expr, ExprKind, Operator, STRENGTHS};
use crate::value::{Operation, Value};

/// The most fields after a value: `a.b.c` has two.
const MAX_FIELDS: usize = 64;

pub(super) fn parse(text: &str, limits: FormulaLimits) -> Result<Expr, FormulaError> {
    if let Some(most) = limits.passed_by(text) {
        return Err(FormulaError::too_long(most));
    }
    let mut parser = Parser {
        lexer: Lexer::new(text),
        token: Token::End,
        at: 0,
        depth: 0,
        max_depth: limits.max_depth(),
    };
    let result = parser.advance().and_then(|()| {
        let expr = parser.expr()?;
        match parser.token {
            Token::End => Ok(expr),
            _ => Err(parser.unexpected()),
        }
    });
    result.map_err(|error| error.placed(text))
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    /// The token that nobody used yet, and its first byte.
    token: Token,
    at: usize,
    depth: usize,
    max_depth: usize,
}

type Parsed = Result<Expr, FormulaError>;

impl Parser<'_> {
    fn advance(&mut self) -> Result<(), FormulaError> {
        (self.token, self.at) = self.lexer.next()?;
        Ok(())
    }

    fn is(&self, symbol: &str) -> bool {
        matches!(self.token, Token::Symbol(found) if found == symbol)
    }

    /// Moves over the symbol when it is there.
    fn skip(&mut self, symbol: &str) -> Result<bool, FormulaError> {
        let is_there = self.is(symbol);
        if is_there {
            self.advance()?;
        }
        Ok(is_there)
    }

    fn expect(&mut self, symbol: &str) -> Result<(), FormulaError> {
        if self.skip(symbol)? {
            return Ok(());
        }
        Err(FormulaError::syntax(
            self.at,
            format!("A '{symbol}' is missing"),
        ))
    }

    fn unexpected(&self) -> FormulaError {
        let found = match &self.token {
            Token::End => return FormulaError::syntax(self.at, "The formula ends too early"),
            Token::Symbol(symbol) => format!("'{symbol}'"),
            Token::Word(word) => format!("'{word}'"),
            Token::QuotedName(_) => "a name".to_owned(),
            Token::Number(_) => "a number".to_owned(),
            Token::Text(_) | Token::Template => "a text".to_owned(),
        };
        FormulaError::syntax(self.at, format!("There is {found} at a wrong place"))
    }

    fn deeper(&mut self, inner: impl FnOnce(&mut Self) -> Parsed) -> Parsed {
        let most = self.max_depth;
        if self.depth >= most {
            return Err(FormulaError::new(
                FormulaErrorKind::Limit,
                self.at,
                format!("The formula has more than {most} levels"),
            ));
        }
        self.depth += 1;
        let expr = inner(self)?;
        self.depth -= 1;
        Ok(expr)
    }

    fn expr(&mut self) -> Parsed {
        self.deeper(|parser| parser.level(0))
    }

    /// Operators of this strength and all stronger ones. Each of them is one call and not one for each strength, so that a deep formula
    /// needs a small stack.
    fn level(&mut self, least: usize) -> Parsed {
        let mut expr = self.signed()?;
        while let Some(operator) = self.operator()
            && operator.strength() >= least
        {
            let strength = operator.strength();
            expr = self.chain(expr, strength, |parser| parser.level(strength + 1))?;
        }
        Ok(expr)
    }

    /// The operators of one strength after the first value.
    fn chain(
        &mut self,
        first: Expr,
        strength: usize,
        next: impl Fn(&mut Self) -> Parsed,
    ) -> Parsed {
        let mut rest = Vec::new();
        while let Some(operator) = self.operator()
            && operator.strength() == strength
        {
            self.advance()?;
            // The place of an error is the value after the operator.
            rest.push((operator, next(self)?));
        }
        if rest.is_empty() {
            return Ok(first);
        }
        let at = first.at;
        Ok(Expr {
            kind: ExprKind::Chain(Box::new(first), rest),
            at,
        })
    }

    fn operator(&self) -> Option<Operator> {
        Some(match &self.token {
            Token::Word(word) => match word.as_str() {
                "Or" => Operator::Or,
                "And" => Operator::And,
                "in" => Operator::In,
                "exactin" => Operator::ExactIn,
                _ => return None,
            },
            Token::Symbol(symbol) => match *symbol {
                "||" => Operator::Or,
                "&&" => Operator::And,
                "=" => Operator::Equal,
                "<>" => Operator::NotEqual,
                "<" => Operator::Less,
                "<=" => Operator::LessOrEqual,
                ">" => Operator::Greater,
                ">=" => Operator::GreaterOrEqual,
                "&" => Operator::Join,
                "+" => Operator::Calculate(Operation::Add),
                "-" => Operator::Calculate(Operation::Subtract),
                "*" => Operator::Calculate(Operation::Multiply),
                "/" => Operator::Calculate(Operation::Divide),
                "^" => Operator::Power,
                _ => return None,
            },
            _ => return None,
        })
    }

    /// A value with signs in front. A power is stronger: `-2 ^ 2` is `-4`.
    fn signed(&mut self) -> Parsed {
        let at = self.at;
        let make = if self.is("-") {
            ExprKind::Negative
        } else if self.is("!") || self.token == Token::Word("Not".to_owned()) {
            ExprKind::Not
        } else {
            let first = self.with_ending()?;
            return self.chain(first, STRENGTHS - 1, |parser| {
                if parser.is("-") {
                    parser.deeper(Self::signed)
                } else {
                    parser.with_ending()
                }
            });
        };
        self.advance()?;
        // `Not(...)` with another number of arguments is a mistake that a call reports better.
        let inner = self.deeper(Self::signed)?;
        Ok(Expr {
            kind: make(Box::new(inner)),
            at,
        })
    }

    /// A value and what follows it directly: fields and `%`.
    fn with_ending(&mut self) -> Parsed {
        let mut expr = self.primary()?;
        let mut fields = 0;
        loop {
            let at = self.at;
            let kind = if self.skip("%")? {
                ExprKind::Percent(Box::new(expr))
            } else if self.skip(".")? {
                let (Token::Word(name) | Token::QuotedName(name)) = &self.token else {
                    return Err(self.unexpected());
                };
                let name = name.clone();
                self.advance()?;
                if self.is("(") {
                    return Err(unknown_function(at, &name));
                }
                ExprKind::Field(Box::new(expr), name)
            } else {
                return Ok(expr);
            };
            fields += 1;
            if fields > MAX_FIELDS {
                return Err(FormulaError::new(
                    FormulaErrorKind::Limit,
                    at,
                    format!("A value has more than {MAX_FIELDS} fields in a row"),
                ));
            }
            expr = Expr { kind, at };
        }
    }

    fn primary(&mut self) -> Parsed {
        let at = self.at;
        let kind = match std::mem::replace(&mut self.token, Token::End) {
            Token::Number(number) => {
                self.advance()?;
                ExprKind::Literal(Value::Number(number))
            }
            Token::Text(text) => {
                self.advance()?;
                ExprKind::Literal(Value::Text(text))
            }
            Token::Template => self.template()?,
            Token::QuotedName(name) => {
                self.advance()?;
                ExprKind::QuotedName(name)
            }
            Token::Word(word) => {
                self.advance()?;
                match word.as_str() {
                    _ if self.is("(") => self.call(&word, at)?,
                    "true" => ExprKind::Literal(Value::Boolean(true)),
                    "false" => ExprKind::Literal(Value::Boolean(false)),
                    "And" | "Or" | "in" | "exactin" | "As" => {
                        let message = format!("There is '{word}' at a wrong place");
                        return Err(FormulaError::syntax(at, message));
                    }
                    _ => ExprKind::Name(word),
                }
            }
            Token::Symbol("(") => {
                self.advance()?;
                let inner = self.expr()?;
                self.expect(")")?;
                return Ok(inner);
            }
            Token::Symbol("[") => {
                self.advance()?;
                ExprKind::Table(self.list("]", |_| false)?)
            }
            Token::Symbol("{") => {
                self.advance()?;
                ExprKind::Record(self.fields()?)
            }
            token => {
                self.token = token;
                return Err(self.unexpected());
            }
        };
        Ok(Expr { kind, at })
    }

    /// The formulas up to the closing symbol. The opening one is behind us. The function tells which place can have a name with `As`.
    fn list(
        &mut self,
        end: &str,
        can_have_name: impl Fn(usize) -> bool,
    ) -> Result<Vec<Expr>, FormulaError> {
        let mut items = Vec::new();
        if self.skip(end)? {
            return Ok(items);
        }
        loop {
            let item = self.expr()?;
            items.push(if can_have_name(items.len()) {
                self.with_name(item)?
            } else {
                item
            });
            if !self.skip(",")? {
                self.expect(end)?;
                return Ok(items);
            }
        }
    }

    /// `As Order` after an argument.
    fn with_name(&mut self, expr: Expr) -> Parsed {
        if self.token != Token::Word("As".to_owned()) {
            return Ok(expr);
        }
        self.advance()?;
        let (Token::Word(name) | Token::QuotedName(name)) = &self.token else {
            return Err(self.unexpected());
        };
        let name = name.clone();
        self.advance()?;
        let at = expr.at;
        Ok(Expr {
            kind: ExprKind::As(Box::new(expr), name),
            at,
        })
    }

    fn fields(&mut self) -> Result<Vec<(String, Expr)>, FormulaError> {
        let mut fields: Vec<(String, Expr)> = Vec::new();
        if self.skip("}")? {
            return Ok(fields);
        }
        loop {
            let at = self.at;
            let (Token::Word(name) | Token::QuotedName(name)) = &self.token else {
                return Err(self.unexpected());
            };
            let name = name.clone();
            self.advance()?;
            self.expect(":")?;
            if fields.iter().any(|(known, _)| *known == name) {
                let message = format!("The field '{name}' is there two times");
                return Err(FormulaError::syntax(at, message));
            }
            fields.push((name, self.expr()?));
            if !self.skip(",")? {
                self.expect("}")?;
                return Ok(fields);
            }
        }
    }

    fn call(&mut self, name: &str, at: usize) -> Result<ExprKind, FormulaError> {
        let function = functions::find(name).ok_or_else(|| unknown_function(at, name))?;
        self.advance()?;
        let arguments = self.list(")", |index| function.can_have_name(index))?;
        function
            .check_count(arguments.len())
            .map_err(|message| FormulaError::new(FormulaErrorKind::Function, at, message))?;
        Ok(ExprKind::Call(function, arguments))
    }

    /// The current token was `$"`, and the lexer is directly after it.
    fn template(&mut self) -> Result<ExprKind, FormulaError> {
        let mut parts = Vec::new();
        loop {
            let at = self.lexer.at;
            let (text, has_formula) = self.lexer.template_text()?;
            if !text.is_empty() {
                let kind = ExprKind::Literal(Value::Text(text));
                parts.push(Expr { kind, at });
            }
            if !has_formula {
                break;
            }
            self.advance()?;
            parts.push(self.expr()?);
            // The text goes on directly after the bracket, so the lexer must not look for a token there.
            if !self.is("}") {
                return Err(self.unexpected());
            }
        }
        self.advance()?;
        Ok(ExprKind::Template(parts))
    }
}

fn unknown_function(at: usize, name: &str) -> FormulaError {
    let message = format!("The function '{name}' is not supported");
    FormulaError::new(FormulaErrorKind::Function, at, message)
}
