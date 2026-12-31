//! The query language of Redis Search, as far as this crate writes it.

use std::collections::{BTreeMap, HashSet};

/// A question for one record.
#[derive(Debug, Clone, PartialEq)]
pub enum Query {
    All,
    And(Vec<Query>),
    Or(Vec<Query>),
    Not(Box<Query>),
    /// It is better when it fits, but it does not have to.
    Maybe(Box<Query>),
    Missing(String),
    Tags(String, Vec<String>),
    /// From, to, and if the limits themselves fit.
    Range(String, (f64, bool), (f64, bool)),
    Words(String, HashSet<String>),
    /// The field, the biggest distance and the vector.
    Near(String, f64, Vec<u8>),
}

/// The part after the arrow.
#[derive(Debug, Clone, PartialEq)]
pub struct Neighbors {
    pub count: usize,
    pub field: String,
    pub vector: Vec<u8>,
}

pub type Params = BTreeMap<String, Vec<u8>>;

/// Reads a query. A wrong one is an error, as in the server.
pub struct Reader<'a> {
    rest: &'a str,
    params: &'a Params,
    levels: usize,
}

type Result<T> = std::result::Result<T, String>;

impl<'a> Reader<'a> {
    pub fn read(text: &'a str, params: &'a Params) -> Result<(Query, Option<Neighbors>)> {
        let mut reader = Self {
            rest: text,
            params,
            levels: 0,
        };
        let query = reader.list(None)?;
        let neighbors = if reader.take("=>[KNN ") {
            let count = reader.until(' ')?.parse().map_err(|_| "no count")?;
            reader.expect("@")?;
            let field = reader.until(' ')?.to_owned();
            let vector = reader.until(' ')?;
            let vector = reader.param(vector)?.clone();
            reader.expect("AS ")?;
            reader.until(']')?;
            Some(Neighbors {
                count,
                field,
                vector,
            })
        } else {
            None
        };
        if reader.rest.is_empty() {
            Ok((query, neighbors))
        } else {
            Err(format!("Syntax error near {}", reader.rest))
        }
    }

    fn take(&mut self, start: &str) -> bool {
        let rest = self.rest.strip_prefix(start);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn expect(&mut self, start: &str) -> Result<()> {
        if self.take(start) {
            return Ok(());
        }
        Err(format!("Syntax error: expected {start} near {}", self.rest))
    }

    fn until(&mut self, end: char) -> Result<&'a str> {
        let (part, rest) = self.rest.split_once(end).ok_or("Syntax error at the end")?;
        self.rest = rest;
        Ok(part)
    }

    fn param(&self, name: &str) -> Result<&'a Vec<u8>> {
        let name = name
            .strip_prefix('$')
            .ok_or(format!("{name} is no parameter"))?;
        let value = self.params.get(name);
        value.ok_or(format!("No such parameter `{name}`"))
    }

    fn text(&self, name: &str) -> Result<String> {
        let value = String::from_utf8(self.param(name)?.clone());
        value.map_err(|error| error.to_string())
    }

    /// Parts with a space or with `|` between them.
    fn list(&mut self, end: Option<char>) -> Result<Query> {
        self.levels += 1;
        if self.levels > 60 {
            return Err("Parser stack overflow".to_owned());
        }
        let mut parts = vec![self.one()?];
        let mut is_or = None;
        while !self.rest.is_empty() && !self.rest.starts_with("=>") {
            if end.is_some_and(|end| self.rest.starts_with(end)) {
                break;
            }
            let or = self.take(" | ");
            if !or {
                self.expect(" ")?;
            }
            if is_or.is_some_and(|before| before != or) {
                return Err("The test does not mix two kinds without brackets".to_owned());
            }
            is_or = Some(or);
            parts.push(self.one()?);
        }
        self.levels -= 1;
        Ok(match (is_or, parts.pop()) {
            (None, Some(only)) => only,
            (is_or, last) => {
                parts.extend(last);
                if is_or == Some(true) {
                    Query::Or(parts)
                } else {
                    Query::And(parts)
                }
            }
        })
    }

    fn one(&mut self) -> Result<Query> {
        if self.take("*") {
            return Ok(Query::All);
        }
        if self.take("-") {
            return Ok(Query::Not(Box::new(self.one()?)));
        }
        if self.take("~") {
            return Ok(Query::Maybe(Box::new(self.one()?)));
        }
        if self.take("ismissing(@") {
            return Ok(Query::Missing(self.until(')')?.to_owned()));
        }
        if self.take("(") {
            let inside = self.list(Some(')'))?;
            self.expect(")")?;
            return Ok(inside);
        }
        self.expect("@")?;
        let name = self.until(':')?.to_owned();
        if self.take("{") {
            let tags = self.until('}')?.split('|');
            return Ok(Query::Tags(
                name,
                tags.map(|tag| self.tag(tag)).collect::<Result<_>>()?,
            ));
        }
        if self.take("(") {
            let words = self.until(')')?.split(" | ");
            let words = words.map(|word| Ok(self.text(word)?.to_lowercase()));
            return Ok(Query::Words(name, words.collect::<Result<_>>()?));
        }
        if self.take("[VECTOR_RANGE ") {
            let radius = self.until(' ')?;
            let radius = self.text(radius)?.parse().map_err(|_| "no radius")?;
            let vector = self.until(']')?;
            let vector = self.param(vector)?.clone();
            self.expect("=>{$yield_distance_as: ")?;
            self.until('}')?;
            return Ok(Query::Near(name, radius, vector));
        }
        self.expect("[")?;
        let (from, to) = self.until(']')?.split_once(' ').ok_or("no range")?;
        Ok(Query::Range(name, self.limit(from)?, self.limit(to)?))
    }

    fn tag(&self, tag: &str) -> Result<String> {
        if tag == "\"\"" {
            return Ok(String::new());
        }
        if !tag.starts_with('$') {
            let is_plain = tag.chars().all(|letter| letter.is_ascii_alphanumeric());
            return if is_plain {
                Ok(tag.to_owned())
            } else {
                Err(format!("Syntax error: {tag}"))
            };
        }
        // The server reads a backslash as the start of an escape.
        let value = self.text(tag)?;
        let mut letters = value.chars();
        let mut text = String::new();
        while let Some(letter) = letters.next() {
            text.extend(if letter == '\\' {
                letters.next()
            } else {
                Some(letter)
            });
        }
        Ok(text)
    }

    fn limit(&self, limit: &str) -> Result<(f64, bool)> {
        let (limit, is_in) = match limit.strip_prefix('(') {
            Some(limit) => (limit, false),
            None => (limit, true),
        };
        let number = match limit {
            "-inf" => Ok(f64::NEG_INFINITY),
            "+inf" => Ok(f64::INFINITY),
            name => self.text(name)?.parse(),
        };
        Ok((number.map_err(|_| "Expecting numeric")?, is_in))
    }
}
