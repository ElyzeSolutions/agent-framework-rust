//! When the service learns from a conversation.
//!
//! A counter for each conversation and one for each person say how many turns there are. The documents are the ones of the Python
//! toolkit, so its processors can take over.

use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{BoxFuture, Clock};
use agent_framework_transport::iso_time;
use serde_json::Value;

use super::client::MemoryTurn;
use crate::Environment;
use crate::{Container, CosmosError, CosmosErrorKind, Operation, PartitionKey, Query, Scope};

/// The thread of the counter of a person.
const USER_COUNTER: &str = "__counters__";
const MOST_TRIES: u32 = 10;

/// How often the service learns. `None` takes the environment variable with the same name in capital letters, else the default. 0
/// switches a step off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cadence {
    /// Turns between two searches for facts. The default is 2.
    pub fact_extraction_every_n: Option<u32>,
    /// Searches for facts between two clean-ups. The default is 5.
    pub dedup_every_n: Option<u32>,
    /// So many facts are compared in a clean-up. The default is 50.
    pub dedup_pool_size: Option<u32>,
    /// Turns between two summaries of a conversation. The default is 10.
    pub thread_summary_every_n: Option<u32>,
    /// Turns between two summaries of a person. The default is 20.
    pub user_summary_every_n: Option<u32>,
    /// Turns between two searches for episodes. The default is 4.
    pub episode_eval_every_n: Option<u32>,
}

impl Cadence {
    /// The service stores turns and learns nothing.
    #[must_use]
    pub fn without_extraction(mut self) -> Self {
        self.fact_extraction_every_n = Some(0);
        self.thread_summary_every_n = Some(0);
        self.user_summary_every_n = Some(0);
        self
    }

    pub(super) fn resolve(self, environment: &Environment) -> Numbers {
        let number = |own: Option<u32>, name: &str, default: u32| {
            let from_environment = || environment.get(name)?.trim().parse().ok();
            u64::from(own.or_else(from_environment).unwrap_or(default))
        };
        Numbers {
            facts: number(self.fact_extraction_every_n, "FACT_EXTRACTION_EVERY_N", 2),
            dedup: number(self.dedup_every_n, "DEDUP_EVERY_N", 5),
            pool: number(self.dedup_pool_size, "DEDUP_POOL_SIZE", 50),
            thread: number(self.thread_summary_every_n, "THREAD_SUMMARY_EVERY_N", 10),
            user: number(self.user_summary_every_n, "USER_SUMMARY_EVERY_N", 20),
            episodes: number(self.episode_eval_every_n, "EPISODE_EVAL_EVERY_N", 4),
        }
    }
}

/// The cadence with all numbers.
#[derive(Debug, Clone, Copy)]
pub(super) struct Numbers {
    facts: u64,
    dedup: u64,
    pool: u64,
    thread: u64,
    user: u64,
    episodes: u64,
}

/// One piece of learning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MemoryStep {
    /// Finds facts and procedures in the newest turns of a conversation.
    ExtractMemories,
    /// Joins facts of a person that say the same, and replaces old ones.
    Reconcile,
    /// Makes procedures of a person from facts and episodes.
    SynthesizeProcedures,
    /// Finds episodes in a conversation.
    ExtractEpisodes,
    /// Writes the summary of a conversation.
    SummarizeThread,
    /// Writes the summary of a person.
    SummarizeUser,
}

/// What a processor has to do.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemoryJob {
    /// The step.
    pub step: MemoryStep,
    /// The person.
    pub user_id: String,
    /// The conversation that led to the step.
    pub thread_id: String,
    /// So many facts are compared in [`Reconcile`](MemoryStep::Reconcile).
    pub pool_size: u64,
    /// The deployment that learns, when the settings name one.
    pub chat_model: Option<String>,
    /// The folder with the prompts of the program.
    pub prompts: Option<PathBuf>,
}

/// Learns from stored turns: it asks a model and writes memories. This crate only says when it is time.
///
/// It runs in the background. An error is a line in the log, and later steps run.
pub trait MemoryProcessor: Send + Sync {
    /// Does one step.
    fn run<'a>(&'a self, job: &'a MemoryJob) -> BoxFuture<'a, Result<()>>;
}

/// What a processor needs in all jobs.
#[derive(Clone)]
pub(super) struct Learning {
    pub(super) processor: Arc<dyn MemoryProcessor>,
    pub(super) numbers: Numbers,
    pub(super) counters: Arc<dyn Container>,
    pub(super) clock: Arc<dyn Clock>,
    pub(super) chat_model: Option<String>,
    pub(super) prompts: Option<PathBuf>,
}

impl Learning {
    /// Counts a stored turn and does the steps that are due.
    pub(super) async fn learn(self, turn: MemoryTurn) {
        let numbers = self.numbers;
        if numbers.facts + numbers.thread + numbers.user + numbers.episodes == 0 {
            return;
        }
        let id = format!("thread:{}:{}", turn.user_id, turn.thread_id);
        if let Some(count) = self.count(&id, &turn.user_id, &turn.thread_id).await {
            let reconcile = is_due(count, numbers.facts * numbers.dedup);
            for (due, step) in [
                (is_due(count, numbers.facts), MemoryStep::ExtractMemories),
                (reconcile, MemoryStep::Reconcile),
                (reconcile, MemoryStep::SynthesizeProcedures),
                (is_due(count, numbers.episodes), MemoryStep::ExtractEpisodes),
                (is_due(count, numbers.thread), MemoryStep::SummarizeThread),
            ] {
                if due {
                    self.run(step, &turn).await;
                }
            }
        }
        if numbers.user == 0 {
            return;
        }
        let id = format!("user:{}", turn.user_id);
        let count = self.count(&id, &turn.user_id, USER_COUNTER).await;
        if count.is_some_and(|count| is_due(count, numbers.user)) {
            self.run(MemoryStep::SummarizeUser, &turn).await;
        }
    }

    async fn run(&self, step: MemoryStep, turn: &MemoryTurn) {
        let job = MemoryJob {
            step,
            user_id: turn.user_id.clone(),
            thread_id: turn.thread_id.clone(),
            pool_size: self.numbers.pool,
            chat_model: self.chat_model.clone(),
            prompts: self.prompts.clone(),
        };
        if let Err(error) = self.processor.run(&job).await {
            // Safe in a log: `step` is a word of this crate.
            tracing::warn!(?step, error = %log_text(&error), "Failed to process stored conversation turns");
        }
    }

    async fn count(&self, id: &str, user_id: &str, thread_id: &str) -> Option<u64> {
        let now = iso_time(self.clock.wall(), 6);
        increment(&*self.counters, id, user_id, thread_id, &now)
            .await
            .inspect_err(|error| tracing::warn!(error = %log_text(error), "Failed to count conversation turns"))
            .ok()
    }
}

/// True when the turn with this number ends a group of `every` turns.
fn is_due(count: u64, every: u64) -> bool {
    every > 0 && count.is_multiple_of(every)
}

/// Adds one to a counter and returns the new number.
///
/// The `ETag` finds a race: the slower writer reads the counter again. After an unclear answer the counter itself shows if the turn
/// is counted.
async fn increment(
    counters: &dyn Container,
    id: &str,
    user_id: &str,
    thread_id: &str,
    now: &str,
) -> Result<u64, CosmosError> {
    let partition = PartitionKey::levels([user_id, thread_id]);
    let scope = Scope::Partition(partition.clone());
    let query = Query::new("SELECT * FROM c WHERE c.id = @id", scope).with("@id", id);
    let mut tries = 0;
    let mut unclear = None;
    loop {
        let found = counters.query(&query).await?.into_iter().next();
        let field = |name| found.as_ref()?.get(name);
        if let Some(sent) = unclear.take()
            && field("count").and_then(Value::as_u64) == Some(sent)
            && field("updated_at").and_then(Value::as_str) == Some(now)
        {
            return Ok(sent);
        }
        let (operation, count) = next_counter(found, id, user_id, thread_id, now);
        let Err(error) = counters.batch(&partition, &[operation]).await else {
            return Ok(count);
        };
        tries += 1;
        match error.kind() {
            _ if tries >= MOST_TRIES => return Err(error),
            CosmosErrorKind::Unclear => unclear = Some(count),
            CosmosErrorKind::Changed | CosmosErrorKind::Conflict => {}
            // The counter is gone, not the container.
            CosmosErrorKind::NotFound if error.operation().is_some() => {}
            _ => return Err(error),
        }
    }
}

fn next_counter(
    found: Option<Value>,
    id: &str,
    user_id: &str,
    thread_id: &str,
    now: &str,
) -> (Operation, u64) {
    let old = match found {
        Some(Value::Object(old)) => Some(old),
        _ => None,
    };
    let is_new = old.is_none();
    let mut counter: JsonMap = old.unwrap_or_default();
    let etag = counter
        .get("_etag")
        .and_then(Value::as_str)
        .map(str::to_owned);
    counter.retain(|name, _| !name.starts_with('_'));
    let before = counter
        .get("count")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let count = before + 1;
    // The processor of the toolkit that runs outside keeps these two together. So they stay as they are when they exist.
    if !counter.contains_key("last_batch_lsn") {
        counter.insert("last_batch_lsn".into(), Value::Null);
        counter.insert("last_batch_old_count".into(), before.into());
    }
    for (name, value) in [
        ("id", Value::from(id)),
        ("user_id", user_id.into()),
        ("thread_id", thread_id.into()),
        ("count", count.into()),
        ("updated_at", now.into()),
        ("last_owner", "inprocess".into()),
    ] {
        counter.insert(name.into(), value);
    }
    counter.entry("created_at").or_insert_with(|| now.into());
    let operation = if is_new {
        Operation::Create(counter)
    } else {
        Operation::Replace {
            id: id.to_owned(),
            document: counter,
            if_match: etag,
        }
    };
    (operation, count)
}
