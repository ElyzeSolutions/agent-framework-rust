//! The part of the query language that the store of vectors uses, with the rule of the service for a missing value: a comparison with it
//! is not true and not false. A query that it does not know is an error, so no test passes by luck.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Parameter(String),
    Sign(&'static str),
}

fn tokens(text: &str) -> Vec<Token> {
    let mut found = Vec::new();
    let mut rest = text.trim_start();
    let is_word = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
    while let Some(first) = rest.chars().next() {
        let length = if first == '"' {
            let mut texts = serde_json::Deserializer::from_str(rest).into_iter::<String>();
            found.push(Token::Text(texts.next().unwrap().unwrap()));
            texts.byte_offset()
        } else if first == '@' {
            let end = rest[1..].find(|letter| !is_word(letter));
            let end = end.map_or(rest.len(), |end| end + 1);
            found.push(Token::Parameter(rest[..end].into()));
            end
        } else if is_word(first) {
            let end = rest.find(|letter| !is_word(letter)).unwrap_or(rest.len());
            found.push(Token::Word(rest[..end].into()));
            end
        } else {
            let signs = [
                ">=", "<=", "!=", ">", "<", "=", "(", ")", "[", "]", "{", "}", ",", ":",
            ];
            let sign = signs.into_iter().find(|sign| rest.starts_with(sign));
            let sign = sign.unwrap_or_else(|| panic!("the service does not know {rest}"));
            found.push(Token::Sign(sign));
            sign.len()
        };
        rest = rest[length..].trim_start();
    }
    found
}

/// A part of a query.
#[derive(Debug, Clone)]
enum Node {
    Field(String),
    Value(Value),
    Object(Vec<(String, Node)>),
    Call(String, Vec<Node>),
    Not(Box<Node>),
    /// The word or the sign between two parts.
    Pair(Box<Node>, String, Box<Node>),
}

struct Reader<'a> {
    tokens: std::iter::Peekable<std::vec::IntoIter<Token>>,
    parameters: &'a [Value],
    used: BTreeSet<String>,
}

impl Reader<'_> {
    fn is_next(&mut self, word: &str) -> bool {
        let next = self.tokens.next_if(|token| match token {
            Token::Word(known) => known == word,
            Token::Sign(known) => *known == word,
            _ => false,
        });
        next.is_some()
    }

    fn take(&mut self, word: &str) {
        let next = self.tokens.peek().cloned();
        assert!(self.is_next(word), "{word} and not {next:?}");
    }

    fn parameter(&mut self, name: String) -> Value {
        let found = self
            .parameters
            .iter()
            .find(|parameter| parameter["name"] == *name);
        let found = found.unwrap_or_else(|| panic!("no parameter {name}"));
        self.used.insert(name);
        found["value"].clone()
    }

    fn count(&mut self) -> usize {
        let Some(Token::Parameter(name)) = self.tokens.next() else {
            panic!("a number must be a parameter");
        };
        self.parameter(name).as_u64().unwrap().try_into().unwrap()
    }

    fn text(&mut self) -> String {
        match self.tokens.next() {
            Some(Token::Text(text)) => text,
            other => panic!("a name and not {other:?}"),
        }
    }

    fn any(&mut self) -> Node {
        let mut left = self.all();
        while self.is_next("OR") {
            left = Node::Pair(Box::new(left), "OR".into(), Box::new(self.all()));
        }
        left
    }

    fn all(&mut self) -> Node {
        let mut left = self.compared();
        while self.is_next("AND") {
            left = Node::Pair(Box::new(left), "AND".into(), Box::new(self.compared()));
        }
        left
    }

    fn compared(&mut self) -> Node {
        if self.is_next("NOT") {
            return Node::Not(Box::new(self.compared()));
        }
        let left = self.one();
        for sign in ["=", "!=", ">=", "<=", ">", "<"] {
            if self.is_next(sign) {
                return Node::Pair(Box::new(left), sign.into(), Box::new(self.one()));
            }
        }
        left
    }

    fn one(&mut self) -> Node {
        if self.is_next("(") {
            let inside = self.any();
            self.take(")");
            return inside;
        }
        if self.is_next("{") {
            let mut entries = Vec::new();
            loop {
                let name = self.text();
                self.take(":");
                entries.push((name, self.one()));
                if !self.is_next(",") {
                    self.take("}");
                    return Node::Object(entries);
                }
            }
        }
        match self.tokens.next() {
            Some(Token::Parameter(name)) => Node::Value(self.parameter(name)),
            Some(Token::Word(word)) if word == "c" => {
                self.take("[");
                let name = self.text();
                self.take("]");
                Node::Field(name)
            }
            Some(Token::Word(word)) if word == "false" => Node::Value(json!(false)),
            Some(Token::Word(name)) => {
                self.take("(");
                let mut arguments = vec![self.one()];
                while self.is_next(",") {
                    arguments.push(self.one());
                }
                self.take(")");
                Node::Call(name, arguments)
            }
            other => panic!("the service does not know {other:?}"),
        }
    }
}

/// `None` is a value that is not defined.
type Found = Option<Value>;

struct Scene<'a> {
    document: &'a Value,
    /// The container.
    spec: &'a Value,
}

impl Scene<'_> {
    fn metric(&self, field: &str) -> &str {
        let policy = &self.spec["vectorEmbeddingPolicy"]["vectorEmbeddings"];
        let mut all = policy.as_array().unwrap().iter();
        let entry = all.find(|entry| entry["path"] == format!("/{field}"));
        entry.unwrap()["distanceFunction"].as_str().unwrap()
    }

    fn value(&self, node: &Node) -> Found {
        match node {
            Node::Field(name) => self.document.get(name).cloned(),
            Node::Value(value) => Some(value.clone()),
            Node::Object(entries) => {
                let entries = entries
                    .iter()
                    .filter_map(|(name, node)| Some((name.clone(), self.value(node)?)));
                Some(Value::Object(entries.collect::<Map<_, _>>()))
            }
            Node::Not(inside) => Some(json!(!self.value(inside)?.as_bool()?)),
            Node::Pair(left, word, right) => self.pair(left, word, right),
            Node::Call(name, arguments) => self.call(name, arguments),
        }
    }

    fn pair(&self, left: &Node, word: &str, right: &Node) -> Found {
        let (left, right) = (self.value(left), self.value(right));
        let truth = |value: &Found| value.as_ref().and_then(Value::as_bool);
        let result = match word {
            "AND" => match (truth(&left), truth(&right)) {
                (Some(false), _) | (_, Some(false)) => false,
                (left, right) => left? && right?,
            },
            "OR" => match (truth(&left), truth(&right)) {
                (Some(true), _) | (_, Some(true)) => true,
                (left, right) => left? || right?,
            },
            sign => {
                let (left, right) = (left?, right?);
                let ordering = match (&left, &right) {
                    (Value::Number(a), Value::Number(b)) => a.as_f64()?.total_cmp(&b.as_f64()?),
                    (Value::String(a), Value::String(b)) => a.cmp(b),
                    (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
                    // Two types have no order and no equality.
                    _ => return None,
                };
                match sign {
                    "=" => ordering.is_eq(),
                    "!=" => ordering.is_ne(),
                    ">" => ordering.is_gt(),
                    ">=" => ordering.is_ge(),
                    "<" => ordering.is_lt(),
                    _ => ordering.is_le(),
                }
            }
        };
        Some(json!(result))
    }

    fn call(&self, name: &str, arguments: &[Node]) -> Found {
        let first = self.value(&arguments[0]);
        let second = || self.value(&arguments[1]);
        let texts = || Some((first.clone()?, second()?));
        let of_texts = |test: fn(&str, &str) -> bool| {
            let (a, b) = texts()?;
            Some(json!(test(a.as_str()?, b.as_str()?)))
        };
        match name {
            "IS_DEFINED" => Some(json!(first.is_some())),
            "IS_NULL" => Some(json!(first?.is_null())),
            "IS_ARRAY" => Some(json!(first.is_some_and(|value| value.is_array()))),
            "IS_STRING" => Some(json!(first.is_some_and(|value| value.is_string()))),
            "ARRAY_CONTAINS" => {
                let (list, item) = texts()?;
                let is_same = |known: &Value| match (known.as_f64(), item.as_f64()) {
                    (Some(a), Some(b)) => a.total_cmp(&b).is_eq(),
                    _ => *known == item,
                };
                Some(json!(list.as_array()?.iter().any(is_same)))
            }
            "STARTSWITH" => of_texts(|text, part| text.starts_with(part)),
            "ENDSWITH" => of_texts(|text, part| text.ends_with(part)),
            "CONTAINS" => of_texts(|text, part| text.contains(part)),
            "VectorDistance" => {
                let Node::Field(field) = &arguments[0] else {
                    panic!("the first argument is a field");
                };
                distance(self.metric(field), &first?, &second()?).map(|score| json!(score))
            }
            other => panic!("the service does not know {other}"),
        }
    }
}

fn distance(metric: &str, a: &Value, b: &Value) -> Option<f64> {
    let read =
        |list: &Value| -> Option<Vec<f64>> { list.as_array()?.iter().map(Value::as_f64).collect() };
    let (a, b) = (read(a)?, read(b)?);
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    Some(match metric {
        "cosine" => dot(&a, &b) / (dot(&a, &a) * dot(&b, &b)).sqrt(),
        "dotproduct" => dot(&a, &b),
        "euclidean" => {
            let ways = a.iter().zip(&b).map(|(a, b)| (a - b).powi(2));
            ways.sum::<f64>().sqrt()
        }
        other => panic!("the service does not know {other}"),
    })
}

/// The order of the types: null, yes or no, numbers, texts.
fn order(a: &Found, b: &Found) -> Ordering {
    let group = |value: &Found| match value {
        None => 0,
        Some(Value::Null) => 1,
        Some(Value::Bool(_)) => 2,
        Some(Value::Number(_)) => 3,
        _ => 4,
    };
    match (a, b) {
        (Some(Value::Number(a)), Some(Value::Number(b))) => {
            a.as_f64().unwrap().total_cmp(&b.as_f64().unwrap())
        }
        (Some(Value::String(a)), Some(Value::String(b))) => a.cmp(b),
        (Some(Value::Bool(a)), Some(Value::Bool(b))) => a.cmp(b),
        _ => group(a).cmp(&group(b)),
    }
}

pub fn run<'a>(
    text: &str,
    parameters: &Value,
    documents: impl Iterator<Item = &'a Value>,
    spec: &Value,
) -> Vec<Value> {
    let parameters = parameters.as_array().unwrap();
    let mut reader = Reader {
        tokens: tokens(text).into_iter().peekable(),
        parameters,
        used: BTreeSet::new(),
    };
    reader.take("SELECT");
    let (mut skip, mut top) = (0, usize::MAX);
    if reader.is_next("TOP") {
        top = reader.count();
    }
    reader.take("VALUE");
    let shown = reader.one();
    reader.take("FROM");
    reader.take("c");
    let filter = reader.is_next("WHERE").then(|| reader.any());
    let mut by = None;
    if reader.is_next("ORDER") {
        reader.take("BY");
        let value = reader.one();
        // The service puts the best score first, and it wants no word for that.
        let is_score = matches!(value, Node::Call(..));
        let is_up = is_score || reader.is_next("ASC");
        if !is_up {
            reader.take("DESC");
        }
        by = Some((value, !is_up));
    }
    if reader.is_next("OFFSET") {
        skip = reader.count();
        reader.take("LIMIT");
        top = reader.count();
    }
    assert_eq!(reader.tokens.next(), None, "the end of the query");
    assert_eq!(
        reader.used.len(),
        parameters.len(),
        "a parameter is not used"
    );
    let scenes = documents.map(|document| Scene { document, spec });
    let fits = |scene: &Scene<'_>| {
        filter
            .as_ref()
            .is_none_or(|filter| scene.value(filter) == Some(json!(true)))
    };
    let mut found: Vec<_> = scenes.filter(fits).collect();
    if let Some((value, mut is_down)) = by {
        if let Node::Call(_, arguments) = &value {
            let Node::Field(field) = &arguments[0] else {
                panic!("the first argument is a field");
            };
            let policy = found.first().map(|scene| scene.metric(field));
            is_down = policy != Some("euclidean");
            // The index has no entry for a document without a vector.
            found.retain(|scene| scene.value(&value).is_some());
        }
        found.sort_by(|a, b| {
            let ordering = order(&a.value(&value), &b.value(&value));
            if is_down {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }
    let shown = found.iter().filter_map(|scene| scene.value(&shown));
    shown.skip(skip).take(top).collect()
}
