//! The options of one call.

use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::read_options;
use agent_framework_vectors::store::http::Call;
use serde::Deserialize;
use serde_json::Value;

/// For an operation that has no options.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct None {}

pub(crate) fn no_options(options: &JsonMap) -> Result<()> {
    read_options::<None>(options).map(drop)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TimeoutOption {
    /// Seconds.
    pub(crate) timeout: Option<u64>,
}

/// How to make a collection. Null values are left out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateOptions {
    timeout: Option<u64>,
    shard_number: Option<Value>,
    replication_factor: Option<Value>,
    write_consistency_factor: Option<Value>,
    on_disk_payload: Option<Value>,
    optimizers_config: Option<Value>,
    wal_config: Option<Value>,
}

impl CreateOptions {
    /// Adds the options to the request.
    pub(crate) fn apply(self, mut body: JsonMap, call: Call) -> Call {
        let options = [
            ("shard_number", self.shard_number),
            ("replication_factor", self.replication_factor),
            ("write_consistency_factor", self.write_consistency_factor),
            ("on_disk_payload", self.on_disk_payload),
            ("optimizers_config", self.optimizers_config),
            ("wal_config", self.wal_config),
        ];
        let options = options.into_iter();
        body.extend(options.filter_map(|(name, value)| Some((name.to_owned(), value?))));
        with_timeout(call, self.timeout).body(body.into())
    }
}

/// The options of a write.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteOptions {
    ordering: Option<String>,
    shard_key_selector: Option<Value>,
    timeout: Option<u64>,
}

impl WriteOptions {
    pub(crate) fn apply(&self, mut body: JsonMap, call: Call) -> Call {
        // Without it the server answers before the records are there.
        let mut call = with_timeout(call.query("wait", true), self.timeout);
        if let Some(ordering) = &self.ordering {
            call = call.query("ordering", ordering);
        }
        add(&mut body, "shard_key", self.shard_key_selector.as_ref());
        call.body(body.into())
    }
}

/// The options of a read or a search.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchOptions {
    consistency: Option<Value>,
    shard_key_selector: Option<Value>,
    timeout: Option<u64>,
    pub(crate) search_params: Option<Value>,
}

impl SearchOptions {
    /// The options of a read: the same without the ones for a search.
    pub(crate) fn for_read(options: &JsonMap) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ReadOptions {
            consistency: Option<Value>,
            shard_key_selector: Option<Value>,
            timeout: Option<u64>,
        }
        let options: ReadOptions = read_options(options)?;
        Ok(Self {
            consistency: options.consistency,
            shard_key_selector: options.shard_key_selector,
            timeout: options.timeout,
            search_params: None,
        })
    }

    pub(crate) fn apply(&self, mut body: JsonMap, call: Call) -> Call {
        let mut call = with_timeout(call, self.timeout);
        // It is a number or a word.
        match &self.consistency {
            Some(Value::String(word)) => call = call.query("consistency", word),
            Some(value) if !value.is_null() => call = call.query("consistency", value),
            _ => {}
        }
        add(&mut body, "shard_key", self.shard_key_selector.as_ref());
        add(&mut body, "params", self.search_params.as_ref());
        call.body(body.into())
    }
}

fn with_timeout(call: Call, timeout: Option<u64>) -> Call {
    match timeout {
        Some(timeout) => call.query("timeout", timeout),
        None => call,
    }
}

fn add(body: &mut JsonMap, name: &str, value: Option<&Value>) {
    if let Some(value) = value.filter(|value| !value.is_null()) {
        body.insert(name.to_owned(), value.clone());
    }
}
