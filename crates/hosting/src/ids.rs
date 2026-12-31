//! New ids.

use uuid::Uuid;

/// A new id that nobody can guess, for example `resp_` and 32 hexadecimal letters.
#[must_use]
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4().simple())
}

const ENTROPY: usize = 32;
const PARTITION: usize = 16;

/// Makes the ids of one answer. All of them end with the same 16 letters as the id of the conversation, so a store can keep them
/// together.
#[derive(Debug, Clone)]
pub struct IdGenerator {
    response_id: String,
    conversation_id: String,
    partition: String,
}

impl IdGenerator {
    /// Uses these ids, or makes new ones.
    #[must_use]
    pub fn new(response_id: Option<String>, conversation_id: Option<String>) -> Self {
        let partition = conversation_id.as_deref().and_then(partition_of);
        let partition = partition.map(str::to_owned);
        // An id without a partition is a name that a person chose. Then the other ids have none either.
        let partition = match (partition, &conversation_id) {
            (Some(partition), _) => partition,
            (None, Some(_)) => String::new(),
            (None, None) => letters(PARTITION),
        };
        Self {
            response_id: response_id.unwrap_or_else(|| with_partition("resp", &partition)),
            conversation_id: conversation_id.unwrap_or_else(|| with_partition("conv", &partition)),
            partition,
        }
    }

    /// The id of the answer.
    #[must_use]
    pub fn response_id(&self) -> &str {
        &self.response_id
    }

    /// The id of the conversation.
    #[must_use]
    pub fn conversation_id(&self) -> &str {
        &self.conversation_id
    }

    /// A new id with this prefix, for example `msg`. An empty prefix gives `id`.
    #[must_use]
    pub fn next(&self, prefix: &str) -> String {
        let prefix = if prefix.is_empty() { "id" } else { prefix };
        with_partition(prefix, &self.partition)
    }
}

fn with_partition(prefix: &str, partition: &str) -> String {
    format!("{prefix}_{}{partition}", letters(ENTROPY))
}

fn partition_of(id: &str) -> Option<&str> {
    let body = id.split('_').filter(|part| !part.is_empty()).nth(1)?;
    let start = body.len().checked_sub(PARTITION)?;
    (start >= ENTROPY).then(|| body.get(start..)).flatten()
}

/// Letters and digits that nobody can guess.
fn letters(count: usize) -> String {
    const ALL: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let random = std::iter::repeat_with(|| {
        let bytes = Uuid::new_v4().into_bytes();
        // Two bytes of an id say its version.
        let is_random = |(at, byte)| (at != 6 && at != 8).then_some(byte);
        bytes.into_iter().enumerate().filter_map(is_random)
    });
    // Larger values would make the first letters more likely.
    let fair = random.flatten().filter(|byte| *byte < 248);
    fair.filter_map(|byte| ALL.get(usize::from(byte % 62)))
        .take(count)
        .map(|byte| char::from(*byte))
        .collect()
}
