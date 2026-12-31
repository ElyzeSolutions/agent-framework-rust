//! Counts of tokens.

use agent_framework_core::types::UsageDetails;
use serde_json::Value;

use super::json::Fields;

const CREATED: &str = "cache_creation_input_tokens";
const READ: &str = "cache_read_input_tokens";
/// The names of the service with its namespace. Older readers use them.
const OWN_CREATED: &str = "anthropic.cache_creation_input_tokens";
const OWN_READ: &str = "anthropic.cache_read_input_tokens";

/// Reads the counts of a whole answer.
pub(super) fn read(usage: Option<&Value>) -> Option<UsageDetails> {
    Running::default().total(usage?)
}

/// The counts of one answer while it comes.
///
/// Each event has the total up to now, and the framework adds all counts of a stream. So the stream gives only what is new. The
/// service also leaves out counts that it said before.
#[derive(Default)]
pub(super) struct Running {
    input: Option<i64>,
    created: Option<i64>,
    read: Option<i64>,
    said: UsageDetails,
}

impl Running {
    /// What is new in this event.
    pub(super) fn step(&mut self, usage: &Value) -> Option<UsageDetails> {
        let total = self.total(usage)?;
        let mut new = UsageDetails::new();
        for (name, count) in total.iter() {
            let said = self.said.get(name).unwrap_or(0);
            new.set(
                name.to_owned(),
                count.map(|count| count.saturating_sub(said)),
            );
            self.said.set(name.to_owned(), count);
        }
        Some(new)
    }

    /// The input of the service does not count the tokens of the prompt cache. The framework counts all input.
    fn total(&mut self, usage: &Value) -> Option<UsageDetails> {
        self.input = usage.number("input_tokens").or(self.input);
        self.created = usage.number(CREATED).or(self.created);
        self.read = usage.number(READ).or(self.read);
        let mut total = UsageDetails::new();
        let mut set = |name: &'static str, count: Option<i64>| {
            if count.is_some() {
                total.set(name, count);
            }
        };
        set(UsageDetails::OUTPUT, usage.number("output_tokens"));
        let parts = [self.input, self.created, self.read];
        let sum = parts.into_iter().flatten().reduce(i64::saturating_add);
        set(UsageDetails::INPUT, sum);
        set(OWN_CREATED, self.created);
        set(UsageDetails::CACHE_CREATION, self.created);
        set(OWN_READ, self.read);
        set(UsageDetails::CACHE_READ, self.read);
        let details = usage.field("output_tokens_details");
        let thinking = details.and_then(|details| details.number("thinking_tokens"));
        set(UsageDetails::REASONING, thinking);
        (!total.is_empty()).then_some(total)
    }
}
