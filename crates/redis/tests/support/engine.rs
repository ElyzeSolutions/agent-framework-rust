//! Redis Search: the commands.

use std::cmp::Ordering;

use super::data::{Data, Entry};
use super::index::{Hit, Index, Seen};
use super::query::{Params, Reader};
use super::wire::Reply;

/// The words after a query, by name.
struct Options {
    words: Vec<Vec<u8>>,
}

impl Options {
    fn place(&self, name: &str) -> Option<usize> {
        self.words.iter().position(|word| word == name.as_bytes())
    }

    fn text(&self, name: &str, step: usize) -> Option<String> {
        let word = self.words.get(self.place(name)? + step)?;
        String::from_utf8(word.clone()).ok()
    }

    fn number(&self, name: &str, step: usize) -> Option<usize> {
        self.text(name, step)?.parse().ok()
    }

    fn list(&self, name: &str) -> Vec<String> {
        let count = self.number(name, 1).unwrap_or_default();
        (0..count)
            .filter_map(|index| self.text(name, 2 + index))
            .collect()
    }

    fn params(&self) -> Params {
        let Some(place) = self.place("PARAMS") else {
            return Params::new();
        };
        let count = self.number("PARAMS", 1).expect("a count");
        let (pairs, rest) = self.words[place + 2..place + 2 + count].as_chunks::<2>();
        assert_eq!(rest.len(), 0);
        let pairs = pairs.iter();
        pairs
            .map(|[name, value]| {
                (
                    String::from_utf8(name.clone()).expect("a name"),
                    value.clone(),
                )
            })
            .collect()
    }
}

fn compare(left: Option<&Seen>, right: Option<&Seen>, is_down: bool) -> Ordering {
    let order = match (left, right) {
        (Some(Seen::Number(left)), Some(Seen::Number(right))) => left.total_cmp(right),
        (Some(Seen::Tags(left)), Some(Seen::Tags(right))) => left.cmp(right),
        // Nothing is last in both directions.
        (left, right) => {
            let is_empty = |seen: Option<&Seen>| matches!(seen, None | Some(Seen::Null));
            return is_empty(left).cmp(&is_empty(right));
        }
    };
    if is_down { order.reverse() } else { order }
}

impl Data {
    pub fn search(&mut self, name: &str, words: &[Vec<u8>]) -> Reply {
        let texts = |words: &[Vec<u8>]| -> Vec<String> {
            words
                .iter()
                .map(|word| String::from_utf8(word.clone()).expect("a text"))
                .collect()
        };
        if name == "FT._LIST" {
            return Reply::List(self.indexes.keys().map(Reply::word).collect());
        }
        let index = &words[0];
        if name == "FT.CREATE" {
            if self.indexes.contains_key(index) {
                return Reply::error("Index already exists");
            }
            self.indexes
                .insert(index.clone(), Index::read(&texts(&words[1..])));
            return Reply::Ok;
        }
        let Some(found) = self.indexes.get(index).cloned() else {
            return Reply::error("SEARCH_INDEX_NOT_FOUND Index not found");
        };
        match name {
            "FT.INFO" => found.info(index),
            "FT.DROPINDEX" => {
                self.indexes.remove(index);
                if words.get(1).is_some_and(|word| word == b"DD") {
                    let mine = |(key, entry): (&Vec<u8>, &Entry)| {
                        found.row(key, entry).map(|_| key.clone())
                    };
                    let keys: Vec<_> = self.keys.iter().filter_map(mine).collect();
                    for key in keys {
                        self.remove(&key);
                    }
                }
                Reply::Ok
            }
            _ => {
                let options = Options {
                    words: words[2..].to_vec(),
                };
                let query = String::from_utf8(words[1].clone()).expect("a query");
                assert_eq!(options.text("DIALECT", 1).as_deref(), Some("2"));
                let answer = if name == "FT.AGGREGATE" {
                    self.best(&found, &query, &options)
                } else {
                    self.find(&found, &query, &options)
                };
                answer.unwrap_or_else(Reply::error)
            }
        }
    }

    /// All records that fit, the oldest first.
    fn hits(&self, index: &Index, query: &str, options: &Options) -> Result<Vec<Hit>, String> {
        let params = options.params();
        let (query, neighbors) = Reader::read(query, &params)?;
        let mut hits = Vec::new();
        for (key, entry) in &self.keys {
            let Some(row) = index.row(key, entry) else {
                continue;
            };
            let mut hit = Hit {
                key: key.clone(),
                distance: None,
                points: 0.0,
            };
            if !index.fits(&query, &row, &mut hit)? {
                continue;
            }
            if let Some(neighbors) = &neighbors {
                hit.distance = index.distance(&neighbors.field, &row, &neighbors.vector)?;
                if hit.distance.is_none() {
                    continue;
                }
            }
            hits.push(hit);
        }
        hits.sort_by_key(|hit| self.ages.get(&hit.key));
        if let Some(neighbors) = neighbors {
            hits.sort_by(|left, right| {
                left.distance
                    .partial_cmp(&right.distance)
                    .expect("a number")
            });
            hits.truncate(neighbors.count);
        }
        Ok(hits)
    }

    fn find(&self, index: &Index, query: &str, options: &Options) -> Result<Reply, String> {
        let mut hits = self.hits(index, query, options)?;
        if let Some(name) = options.text("SORTBY", 1) {
            let is_down = options.text("SORTBY", 2).as_deref() == Some("DESC");
            if name == "_af_distance" {
                hits.sort_by(|left, right| {
                    left.distance
                        .partial_cmp(&right.distance)
                        .expect("a number")
                });
            } else {
                assert!(index.field(&name)?.has("SORTABLE"));
                let value = |hit: &Hit| index.row(&hit.key, &self.keys[&hit.key])?.remove(&name);
                let mut pairs: Vec<_> = hits.into_iter().map(|hit| (value(&hit), hit)).collect();
                pairs.sort_by(|(left, _), (right, _)| {
                    compare(left.as_ref(), right.as_ref(), is_down)
                });
                hits = pairs.into_iter().map(|(_, hit)| hit).collect();
            }
        } else if options.place("SCORER").is_some() {
            hits.sort_by(|left, right| right.points.total_cmp(&left.points));
        }
        let mut reply = vec![Reply::Number(hits.len() as i64)];
        let (skip, top) = (options.number("LIMIT", 1), options.number("LIMIT", 2));
        for hit in hits
            .iter()
            .skip(skip.unwrap_or_default())
            .take(top.unwrap_or(10))
        {
            reply.push(Reply::text(&hit.key));
            if options.place("NOCONTENT").is_some() {
                continue;
            }
            let mut fields = Vec::new();
            for name in options.list("RETURN") {
                let value = if name == "_af_distance" {
                    hit.distance
                        .map(|distance| distance.to_string().into_bytes())
                } else {
                    self.value(&hit.key, &name)
                };
                if let Some(value) = value {
                    fields.extend([Reply::text(name), Reply::Bytes(value)]);
                }
            }
            reply.push(Reply::List(fields));
        }
        Ok(Reply::List(reply))
    }

    fn value(&self, key: &[u8], name: &str) -> Option<Vec<u8>> {
        match self.keys.get(key)? {
            Entry::Hash(hash) => hash.get(name).cloned(),
            _ => None,
        }
    }

    /// The search for words and meaning. It reads the weights from the formula.
    fn best(&self, index: &Index, query: &str, options: &Options) -> Result<Reply, String> {
        let mut hits = self.hits(index, query, options)?;
        let formula = options
            .words
            .iter()
            .filter_map(|word| std::str::from_utf8(word).ok());
        let formula = formula
            .into_iter()
            .find(|word| word.contains("*@__score + "))
            .ok_or("no formula")?;
        let (words, vector) = formula.split_once("*@__score + ").ok_or("no formula")?;
        let vector = vector
            .strip_suffix("*@vector_similarity")
            .ok_or("no formula")?;
        let weight = |text: &str| text.parse::<f64>().map_err(|error| error.to_string());
        let (words, vector) = (weight(words)?, weight(vector)?);
        let score = |hit: &Hit| {
            let distance = hit.distance.unwrap_or_default().max(0.0);
            words * hit.points + vector * (2.0 - distance) / 2.0
        };
        hits.sort_by(|left, right| score(right).total_cmp(&score(left)));
        hits.truncate(options.number("MAX", 1).ok_or("no MAX")?);
        let mut reply = vec![Reply::Number(hits.len() as i64)];
        for hit in &hits {
            let mut fields = Vec::new();
            for name in options.list("LOAD") {
                let name = name.trim_start_matches('@').to_owned();
                if let Some(value) = self.value(&hit.key, &name) {
                    fields.extend([Reply::text(name), Reply::Bytes(value)]);
                }
            }
            fields.extend([
                Reply::text("hybrid_score"),
                Reply::text(score(hit).to_string()),
            ]);
            reply.push(Reply::List(fields));
        }
        Ok(Reply::List(reply))
    }
}
