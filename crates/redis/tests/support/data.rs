//! What the server keeps, and the commands without a search.

use std::collections::BTreeMap;

use serde_json::Value;

use super::index::Index;
use super::wire::{Reply, Words};

const WRONG_TYPE: &str = "WRONGTYPE Operation against a key holding the wrong kind of value";

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Text(Vec<u8>),
    List(Words),
    Hash(BTreeMap<String, Vec<u8>>),
    Json(Value),
}

#[derive(Default)]
pub struct Data {
    pub keys: BTreeMap<Vec<u8>, Entry>,
    /// The order in which the keys came. Records with the same value are in this order.
    pub ages: BTreeMap<Vec<u8>, u64>,
    pub indexes: BTreeMap<Vec<u8>, Index>,
    /// Grows with each change of a key.
    changes: BTreeMap<Vec<u8>, u64>,
    clock: u64,
    /// Commands that this server does not have.
    pub unknown: Vec<&'static str>,
}

fn text(word: &[u8]) -> String {
    String::from_utf8(word.to_vec()).expect("a text")
}

fn number(word: &[u8]) -> i64 {
    text(word).parse().expect("a number")
}

/// The part of a list between two places, as Redis counts them.
fn part(length: usize, first: i64, last: i64) -> std::ops::Range<usize> {
    let place = |place: i64| {
        if place < 0 {
            place + length as i64
        } else {
            place
        }
    };
    let first = place(first).max(0) as usize;
    let last = (place(last) + 1).clamp(0, length as i64) as usize;
    first.min(last)..last
}

impl Data {
    pub fn version(&self, key: &[u8]) -> u64 {
        self.changes.get(key).copied().unwrap_or_default()
    }

    fn touch(&mut self, key: &[u8]) {
        self.clock += 1;
        self.changes.insert(key.to_vec(), self.clock);
        if self.keys.contains_key(key) {
            self.ages.entry(key.to_vec()).or_insert(self.clock);
        } else {
            self.ages.remove(key);
        }
    }

    pub fn remove(&mut self, key: &[u8]) -> bool {
        let was_there = self.keys.remove(key).is_some();
        if was_there {
            self.touch(key);
        }
        was_there
    }

    pub fn run(&mut self, words: &[Vec<u8>]) -> Reply {
        let name = text(&words[0]).to_uppercase();
        if self.unknown.iter().any(|unknown| *unknown == name) {
            return Reply::error(format!("ERR unknown command '{name}'"));
        }
        let rest = &words[1..];
        match name.as_str() {
            "PING" => Reply::word("PONG"),
            "EVAL" => {
                assert!(text(&rest[0]).contains("FT._LIST"));
                Reply::List(self.indexes.keys().map(Reply::text).collect())
            }
            "CLIENT" | "AUTH" | "SELECT" => Reply::Ok,
            "DEL" => {
                let count = rest.iter().filter(|key| self.remove(key)).count();
                Reply::Number(count as i64)
            }
            "EXISTS" => {
                let count = rest.iter().filter(|key| self.keys.contains_key(*key));
                Reply::Number(count.count() as i64)
            }
            "GET" => match self.keys.get(&rest[0]) {
                None => Reply::Nil,
                Some(Entry::Text(value)) => Reply::text(value),
                Some(_) => Reply::error(WRONG_TYPE),
            },
            "DUMP" => {
                let entry = self.keys.get(&rest[0]);
                entry.map_or(Reply::Nil, |entry| Reply::text(format!("{entry:?}")))
            }
            "SET" => {
                self.keys
                    .insert(rest[0].clone(), Entry::Text(rest[1].clone()));
                self.touch(&rest[0]);
                Reply::Ok
            }
            "LLEN" | "LRANGE" | "RPUSH" | "LTRIM" => self.list(&name, rest),
            "HSET" | "HMGET" | "HGETALL" | "HDEL" => self.hash(&name, rest),
            "JSON.SET" | "JSON.GET" | "JSON.TYPE" | "JSON.DEL" => self.json(&name, rest),
            name if name.starts_with("FT.") => self.search(name, rest),
            name => panic!("The fake server does not know {name}."),
        }
    }

    fn list(&mut self, name: &str, words: &[Vec<u8>]) -> Reply {
        let key = &words[0];
        let mut list = match self.keys.get(key) {
            None => Vec::new(),
            Some(Entry::List(list)) => list.clone(),
            Some(_) => return Reply::error(WRONG_TYPE),
        };
        let place = |index: usize| number(&words[index]);
        match name {
            "LLEN" => return Reply::Number(list.len() as i64),
            "LRANGE" => {
                let part = part(list.len(), place(1), place(2));
                return Reply::List(list[part].iter().map(Reply::text).collect());
            }
            "RPUSH" => list.extend_from_slice(&words[1..]),
            _ => list = list[part(list.len(), place(1), place(2))].to_vec(),
        }
        let length = list.len() as i64;
        if list.is_empty() {
            self.keys.remove(key);
        } else {
            self.keys.insert(key.clone(), Entry::List(list));
        }
        self.touch(key);
        if name == "RPUSH" {
            Reply::Number(length)
        } else {
            Reply::Ok
        }
    }

    fn hash(&mut self, name: &str, words: &[Vec<u8>]) -> Reply {
        let key = &words[0];
        let mut hash = match self.keys.get(key) {
            None => BTreeMap::new(),
            Some(Entry::Hash(hash)) => hash.clone(),
            Some(_) => return Reply::error(WRONG_TYPE),
        };
        let before = hash.len();
        match name {
            "HMGET" => {
                let values = words[1..].iter().map(|name| hash.get(&text(name)));
                let values = values.map(|value| value.map_or(Reply::Nil, Reply::text));
                return Reply::List(values.collect());
            }
            "HGETALL" => {
                let pairs = hash.iter();
                let words = pairs.flat_map(|(name, value)| [Reply::text(name), Reply::text(value)]);
                return Reply::List(words.collect());
            }
            "HDEL" => {
                for name in &words[1..] {
                    hash.remove(&text(name));
                }
            }
            _ => {
                let (pairs, rest) = words[1..].as_chunks::<2>();
                assert!(rest.is_empty() && !pairs.is_empty(), "HSET needs pairs");
                for [name, value] in pairs {
                    hash.insert(text(name), value.clone());
                }
            }
        }
        let change = hash.len().abs_diff(before) as i64;
        self.keys.insert(key.clone(), Entry::Hash(hash));
        self.touch(key);
        Reply::Number(change)
    }

    fn json(&mut self, name: &str, words: &[Vec<u8>]) -> Reply {
        let key = &words[0];
        if self
            .keys
            .get(key)
            .is_some_and(|entry| !matches!(entry, Entry::Json(_)))
        {
            return Reply::error("Existing key has wrong Redis type");
        }
        let found = match self.keys.get_mut(key) {
            Some(Entry::Json(value)) => Some(value),
            _ => None,
        };
        let field = |path: &[u8]| text(path).trim_start_matches("$.").to_owned();
        match name {
            "JSON.SET" => {
                assert_eq!(words[1], b"$");
                let value = serde_json::from_slice(&words[2]).expect("a JSON document");
                self.keys.insert(key.clone(), Entry::Json(value));
                self.touch(key);
                Reply::Ok
            }
            "JSON.TYPE" => found.map_or(Reply::Nil, |_| Reply::List(vec![Reply::text("object")])),
            "JSON.DEL" => {
                let Some(Value::Object(map)) = found else {
                    return Reply::Number(0);
                };
                map.remove(&field(&words[1]));
                self.touch(key);
                Reply::Number(1)
            }
            _ => {
                let Some(value) = found else {
                    return Reply::Nil;
                };
                let paths = &words[1..];
                let part = |path: &Vec<u8>| -> Value {
                    value.get(field(path)).into_iter().cloned().collect()
                };
                Reply::text(match paths {
                    [] => value.to_string(),
                    [path] => part(path).to_string(),
                    paths => {
                        let all = paths.iter().map(|path| (text(path), part(path)));
                        Value::Object(all.collect()).to_string()
                    }
                })
            }
        }
    }
}
