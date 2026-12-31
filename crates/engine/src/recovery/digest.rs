//! Marks of an input, so that a later run knows the same input again without a second copy of it.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, Letters, Message, spaced_json};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// Marks of the texts and files that a caller sent. [`RunInput`](super::RunInput) makes them.
///
/// A run that fails keeps them in its session. When the caller sends the same request again, the next run knows which parts of it the
/// session has already.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestKeys(Option<Arc<[String]>>);

impl RequestKeys {
    /// The marks of these messages.
    pub(super) fn of<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Self {
        Self(Some(keys_of(messages).into()))
    }

    /// The marks, when somebody made them.
    pub(super) fn get(&self) -> Option<Vec<String>> {
        self.0.as_deref().map(<[String]>::to_vec)
    }
}

/// The marks of all texts and files, in order. Two equal texts have two equal marks.
pub(super) fn keys_of<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<String> {
    let mut keys = Vec::new();
    for message in messages {
        let contents = message.contents.iter();
        keys.extend(contents.filter_map(|content| key_of(message, content)));
    }
    keys
}

/// The mark of one part. Only a text or a file has one. The text under the hash is the one of the Python version.
pub(super) fn key_of(message: &Message, content: &Content) -> Option<String> {
    if !matches!(
        content.kind,
        ContentKind::Text(_) | ContentKind::Data(_) | ContentKind::Uri(_)
    ) {
        return None;
    }
    let mut fields = serde_json::to_value(content).ok()?;
    if let Value::Object(fields) = &mut fields {
        fields.remove("additional_properties");
    }
    let parts = json!([message.role, message.author_name, fields]);
    let hash = Sha256::digest(spaced_json(&parts, Letters::Ascii, true));
    let mut key = String::with_capacity(2 * hash.len());
    for byte in hash {
        // Writing to a text never fails.
        let _ = write!(key, "{byte:02x}");
    }
    Some(key)
}

/// Counts equal things, so that each one serves one time.
#[derive(Default)]
pub(crate) struct Counted(HashMap<String, usize>);

impl Counted {
    /// Takes one away. `false`: there is none left.
    pub(crate) fn take(&mut self, key: &str) -> bool {
        let Some(left) = self.0.get_mut(key).filter(|left| **left > 0) else {
            return false;
        };
        *left -= 1;
        true
    }
}

impl FromIterator<String> for Counted {
    fn from_iter<I: IntoIterator<Item = String>>(keys: I) -> Self {
        let mut counts = HashMap::new();
        for key in keys {
            *counts.entry(key).or_default() += 1;
        }
        Self(counts)
    }
}

/// The results in these messages as texts. Two results are the same one when all their JSON is equal, also after a store wrote one. The
/// framework id does not count: the host sends its result without it, and the history gets it with the id of its call.
pub(super) fn results_of<'a>(
    messages: impl IntoIterator<Item = &'a Message>,
) -> impl Iterator<Item = String> {
    results_for(messages, |_| true)
}

/// The same for the results of the calls with these `call_id`s. A long conversation has many results that nobody asks for.
pub(super) fn results_for<'a>(
    messages: impl IntoIterator<Item = &'a Message>,
    is_wanted: impl Fn(&str) -> bool,
) -> impl Iterator<Item = String> {
    let contents = messages.into_iter().flat_map(|message| &message.contents);
    let results = contents.filter(move |content| {
        let result = content.as_function_result();
        result.is_some_and(|result| is_wanted(&result.call_id))
    });
    results.map(|result| {
        let Ok(mut value) = serde_json::to_value(result) else {
            return format!("{result:?}");
        };
        if let Value::Object(fields) = &mut value {
            fields.remove("id");
        }
        spaced_json(&value, Letters::Unicode, true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The value comes from the Python version.
    #[test]
    fn the_mark_is_the_one_of_python() {
        let message = Message::user("go");
        let expected = "6c6d6f099863e8cdcc1e65788dec545442af97ffc99b46a62a26dba365c0d00e";
        assert_eq!(keys_of([&message]), [expected]);
    }
}
