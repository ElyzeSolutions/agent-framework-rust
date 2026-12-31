//! Finds memories.

use agent_framework_types::{Error, ErrorKind, Result, Role};
use redis::{Cmd, Value, cmd};

use super::words::words;
use super::{RedisContext, RedisMemory, TEXT};
use crate::index::text;

/// The memories of one request of [`RedisContext::all`].
const PAGE: usize = 200;
/// What a memory shows.
const FIELDS: [&str; 5] = [TEXT, "role", "conversation_id", "message_id", "author_name"];

impl RedisContext {
    /// The texts of the best memories for a question.
    pub(super) async fn find(&self, question: &str) -> Result<Vec<String>> {
        let inner = &*self.0;
        let words = words(question);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        self.ready().await?;
        let command = match &inner.embedder {
            Some((embedder, index)) => {
                let mut vectors = embedder.embed(&[question], index).await?;
                let vector = vectors.pop().unwrap_or_default();
                self.near(&embedder.field, &words, vector)
            }
            None => self.with_words(&words),
        };
        let answer: Vec<Value> = self.keep(inner.connection.ask(&command).await).await?;
        // The first part is a number. Between the memories there are keys, when the server gives them.
        let found = answer.iter().skip(1);
        let texts = found.filter_map(|part| Some(field(part, TEXT)?.to_owned()));
        Ok(texts.filter(|text| !text.is_empty()).collect())
    }

    /// The query for the words, with a name for each word. The words go next to it.
    fn any_word(words: &[String]) -> String {
        let names: Vec<_> = (0..words.len()).map(|index| format!("$w{index}")).collect();
        format!("@{TEXT}:({})", names.join(" | "))
    }

    fn with_words(&self, words: &[String]) -> Cmd {
        let inner = &*self.0;
        let query = format!("{} {}", Self::any_word(words), inner.scope.query());
        let mut command = cmd("FT.SEARCH");
        command.arg(&inner.index).arg(query);
        command.arg("SCORER").arg("BM25STD");
        command.arg("RETURN").arg(1).arg(TEXT);
        command.arg("LIMIT").arg(0).arg(inner.top);
        add_values(&mut command, words, None);
        command
    }

    /// The nearest memories. A memory with words of the question is better than another one with the same distance.
    fn near(&self, field: &str, words: &[String], vector: Vec<u8>) -> Cmd {
        let inner = &*self.0;
        let (top, weight) = (inner.top, inner.vector_weight);
        let query = format!(
            "(~{} {})=>[KNN {top} @{field} $vector AS vector_distance]",
            Self::any_word(words),
            inner.scope.query()
        );
        let mut command = cmd("FT.AGGREGATE");
        command.arg(&inner.index).arg(query);
        command.arg("SCORER").arg("BM25STD").arg("ADDSCORES");
        command.arg("LOAD").arg(1).arg(format!("@{TEXT}"));
        // A distance is between 0 and 2, a similarity between 0 and 1.
        let similarity = "(2 - (@vector_distance + abs(@vector_distance))/2)/2";
        command.arg("APPLY").arg(similarity);
        command.arg("AS").arg("vector_similarity");
        command.arg("APPLY").arg(format!(
            "{:?}*@__score + {weight:?}*@vector_similarity",
            1.0 - weight
        ));
        command.arg("AS").arg("hybrid_score");
        command
            .arg("SORTBY")
            .arg(2)
            .arg("@hybrid_score")
            .arg("DESC");
        command.arg("MAX").arg(top);
        add_values(&mut command, words, Some(vector));
        command
    }

    /// All memories of the application, the agent and the user, for example to show them to the person.
    ///
    /// # Errors
    ///
    /// The server gave no answer, or an index with other settings is there.
    pub async fn all(&self) -> Result<Vec<RedisMemory>> {
        self.ready().await?;
        let inner = &*self.0;
        let mut memories = Vec::new();
        let mut seen = 0;
        loop {
            let mut command = cmd("FT.SEARCH");
            command.arg(&inner.index).arg(inner.scope.query());
            command.arg("RETURN").arg(FIELDS.len()).arg(&FIELDS);
            command.arg("LIMIT").arg(seen).arg(PAGE);
            command.arg("DIALECT").arg(2);
            let answer: Vec<Value> = self.keep(inner.connection.ask(&command).await).await?;
            let (found, rest) = answer.get(1..).unwrap_or_default().as_chunks::<2>();
            if !rest.is_empty() {
                let text = "Redis gave a memory without its fields.";
                return Err(Error::new(ErrorKind::IntegrationInvalidResponse, text));
            }
            if found.is_empty() {
                return Ok(memories);
            }
            seen += found.len();
            memories.extend(found.iter().filter_map(|[_, fields]| memory(fields)));
        }
    }
}

fn add_values(command: &mut Cmd, words: &[String], vector: Option<Vec<u8>>) {
    let count = words.len() + usize::from(vector.is_some());
    command.arg("PARAMS").arg(2 * count);
    for (index, word) in words.iter().enumerate() {
        command.arg(format!("w{index}")).arg(word);
    }
    if let Some(vector) = vector {
        command.arg("vector").arg(vector);
    }
    command.arg("DIALECT").arg(2);
}

/// `None` when the memory went away during the search.
fn memory(fields: &Value) -> Option<RedisMemory> {
    let owned = |name| field(fields, name).map(str::to_owned);
    Some(RedisMemory {
        text: owned(TEXT)?,
        role: Role::from(owned("role")?),
        conversation_id: owned("conversation_id"),
        message_id: owned("message_id"),
        author_name: owned("author_name"),
    })
}

/// A value of a list of names and values.
fn field<'a>(list: &'a Value, name: &str) -> Option<&'a str> {
    let (pairs, _) = list.as_sequence()?.as_chunks::<2>();
    let mut pairs = pairs.iter();
    pairs.find_map(|[known, value]| text(value).filter(|_| text(known) == Some(name)))
}
