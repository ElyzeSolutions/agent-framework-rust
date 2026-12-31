//! The syntax tree of a formula.

use super::functions::Function;
use crate::value::{Operation, Value};

/// A part of a formula and the byte where it starts.
#[derive(Clone, Debug)]
pub(super) struct Expr {
    pub kind: ExprKind,
    pub at: usize,
}

#[derive(Clone, Debug)]
pub(super) enum ExprKind {
    Literal(Value),
    Name(String),
    /// A name in single quotes.
    QuotedName(String),
    Field(Box<Expr>, String),
    Not(Box<Expr>),
    Negative(Box<Expr>),
    Percent(Box<Expr>),
    /// Operators of the same strength, from left to right. A long chain is flat, so it needs no depth.
    Chain(Box<Expr>, Vec<(Operator, Expr)>),
    Call(&'static Function, Vec<Expr>),
    Record(Vec<(String, Expr)>),
    Table(Vec<Expr>),
    /// A table with a name for its row, `Local.orders As Order`, or a result with the name of its column. Only an argument has it.
    As(Box<Expr>, String),
    /// A text with formulas inside: `$"Hello {name}"`.
    Template(Vec<Expr>),
}

/// An operator between two values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Operator {
    Or,
    And,
    In,
    ExactIn,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Join,
    Calculate(Operation),
    Power,
}

/// The number of strengths: 0 is the weakest one.
pub(super) const STRENGTHS: usize = 8;

impl Operator {
    pub(super) const fn strength(self) -> usize {
        match self {
            Self::Or => 0,
            Self::And => 1,
            Self::In | Self::ExactIn => 2,
            Self::Equal
            | Self::NotEqual
            | Self::Less
            | Self::LessOrEqual
            | Self::Greater
            | Self::GreaterOrEqual => 3,
            Self::Join => 4,
            Self::Calculate(Operation::Add | Operation::Subtract) => 5,
            Self::Calculate(_) => 6,
            Self::Power => 7,
        }
    }
}
