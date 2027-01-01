//! Lets a model write a summary of old messages.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::transcript::{CharacterEstimate, GroupKind, MessageList, Tokenizer};
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatOptions, ChatRequest, CompactionContext, CompactionStrategy,
    Delivery, PreparedCompaction, share,
};

use super::{Pins, SharedTokenizer, require, select_summary_input};
use crate::groups::{GroupRef, Groups};
use crate::reason;
use crate::scope::Scope;

/// The instructions for the model that writes the summary.
pub const DEFAULT_SUMMARIZATION_PROMPT: &str = "\
**Generate a clear and complete summary of the entire conversation in no more than five sentences.**

The summary must always:
- Reflect contributions from both the user and the assistant
- Preserve context to support ongoing dialogue
- Incorporate any previously provided summary
- Emphasize the most relevant and meaningful points

The summary must never:
- Offer critique, correction, interpretation, or speculation
- Highlight errors, misunderstandings, or judgments of accuracy
- Comment on events or ideas not present in the conversation
- Omit any details included in an earlier summary
";

/// After so many failures in a row the log has an error.
const TOO_MANY_FAILURES: u32 = 3;

/// Lets a model write a summary of the oldest messages.
///
/// The summary stays in the conversation, and the model trusts it like each other answer. So use a client that you trust as much as
/// the main one: a bad summary can bring instructions into the conversation.
///
/// A program can also ask for the summary beside the run, with [`prepare`](CompactionStrategy::prepare). It starts at half of the
/// threshold, so the summary is ready when a request needs it. The old messages must have ids, as after each run with
/// compaction, and no later message may have the same one.
///
/// When the client fails, nothing changes and the run goes on. The third failure in a row is an error in the log.
pub struct SummarizationStrategy {
    client: Arc<dyn ChatClient>,
    target: usize,
    threshold: usize,
    prompt: String,
    input_limit: Option<u64>,
    pins: Pins,
    tokenizer: SharedTokenizer,
    failures: AtomicU32,
}

impl SummarizationStrategy {
    /// Keeps at least 4 messages and starts above 6. The model reads at most 8,000 tokens.
    pub fn new(client: impl ChatClient + 'static) -> Self {
        Self {
            client: share(client, |it| it),
            target: 4,
            threshold: 2,
            prompt: DEFAULT_SUMMARIZATION_PROMPT.to_owned(),
            input_limit: Some(8_000),
            pins: Pins::default(),
            tokenizer: Arc::new(CharacterEstimate),
            failures: AtomicU32::new(0),
        }
    }

    /// Sets how many messages stay at least. Instructions do not count.
    ///
    /// # Errors
    ///
    /// The number is 0.
    pub fn with_target_count(mut self, messages: usize) -> Result<Self> {
        require(messages > 0, "target_count must be greater than 0.")?;
        self.target = messages;
        Ok(self)
    }

    /// Sets how many messages more than the target are allowed before a summary is made.
    #[must_use]
    pub fn with_threshold(mut self, messages: usize) -> Self {
        self.threshold = messages;
        self
    }

    /// Sets the instructions. An empty text means the default ones.
    #[must_use]
    pub fn with_prompt(mut self, prompt: impl Into<String>) -> Self {
        let prompt = prompt.into();
        if !prompt.is_empty() {
            self.prompt = prompt;
        }
        self
    }

    /// Sets how many tokens the model reads at most, with the instructions. `None` is no limit.
    ///
    /// # Errors
    ///
    /// The number is 0.
    pub fn with_max_input_tokens(mut self, tokens: Option<u64>) -> Result<Self> {
        require(
            tokens != Some(0),
            "max_summary_input_tokens must be greater than 0.",
        )?;
        self.input_limit = tokens;
        Ok(self)
    }

    /// Sets the counter for the request of the summary.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Arc<dyn Tokenizer>) -> Self {
        self.tokenizer = tokenizer;
        self
    }

    /// Keeps each group for which the rule is true.
    #[must_use]
    pub fn pin(mut self, rule: impl Fn(&GroupRef<'_>) -> bool + Send + Sync + 'static) -> Self {
        self.pins.add(rule);
        self
    }

    /// The visible groups that are too old to stay, when there are more messages than the target and the threshold.
    fn old_groups(&self, groups: &Groups<'_>, threshold: usize) -> Vec<usize> {
        let talk: Vec<_> = groups
            .visible()
            .filter(|group| group.kind() != GroupKind::System)
            .collect();
        let total: usize = talk.iter().map(GroupRef::visible_messages).sum();
        if total <= self.target.saturating_add(threshold) {
            return Vec::new();
        }
        let mut kept = 0;
        let mut newest = 0;
        for group in talk.iter().rev() {
            if kept >= self.target {
                break;
            }
            kept += group.visible_messages();
            newest += 1;
        }
        let old = talk.iter().take(talk.len() - newest);
        old.filter(|group| !self.pins.hold(group))
            .map(GroupRef::index)
            .collect()
    }

    /// Lets the model write a summary of the old groups. The answer has these groups too.
    async fn write(
        &self,
        groups: &Groups<'_>,
        threshold: usize,
    ) -> Result<Option<(Vec<usize>, Message)>> {
        let old = self.old_groups(groups, threshold);
        if old.is_empty() {
            return Ok(None);
        }
        let messages: Vec<Vec<&Message>> = old
            .iter()
            .filter_map(|index| groups.get(*index))
            .map(|group| {
                let visible = group.entries().filter(|entry| !entry.is_excluded());
                visible.map(|entry| entry.message.as_ref()).collect()
            })
            .collect();
        let input = select_summary_input(
            &messages,
            &self.prompt,
            self.input_limit,
            self.tokenizer.as_ref(),
        );
        if input.groups.is_empty() {
            tracing::warn!(
                "Skipping summarization compaction: no complete message group fits within max_summary_input_tokens."
            );
            self.failed();
            return Ok(None);
        }
        let covered: Vec<_> = input
            .groups
            .iter()
            .filter_map(|index| old.get(*index).copied())
            .collect();
        let summary = match self.ask(input.text).await {
            Ok(summary) => summary,
            // Somebody stopped the run. That is no failure of the summary.
            Err(error) if error.kind() == ErrorKind::Cancelled => return Err(error),
            Err(error) => {
                tracing::warn!(
                    "Skipping summarization compaction: summary generation failed ({}).",
                    log_text(&error)
                );
                self.failed();
                return Ok(None);
            }
        };
        if summary.is_empty() {
            tracing::warn!("Skipping summarization compaction: summarizer returned no text.");
            self.failed();
            return Ok(None);
        }
        self.failures.store(0, Ordering::Relaxed);
        let summary = Message::assistant(summary).with_id(summary_id(groups));
        Ok(Some((covered, summary)))
    }

    /// The groups of a prepared summary, when it covers each of them completely and all of them can go.
    fn covered_groups(
        &self,
        groups: &Groups<'_>,
        prepared: &PreparedCompaction,
    ) -> Option<Vec<usize>> {
        let ids: HashSet<&str> = prepared.covers.iter().map(String::as_str).collect();
        let mut covered = Vec::new();
        for group in groups.visible() {
            let visible = group.entries().filter(|entry| !entry.is_excluded());
            let known = visible.filter_map(|entry| entry.message.message_id.as_deref());
            let known = known.filter(|id| ids.contains(id)).count();
            if known == 0 {
                continue;
            }
            if known < group.visible_messages() || self.pins.hold(&group) {
                return None;
            }
            covered.push(group.index());
        }
        Some(covered)
    }

    async fn ask(&self, conversation: String) -> Result<String, Error> {
        let messages = vec![
            Message::system(self.prompt.clone()),
            Message::user(conversation),
        ];
        let request =
            ChatRequest::new(messages, ChatOptions::default()).with_delivery(Delivery::Whole);
        let answer = self.client.respond(request).finish().await?;
        Ok(answer.text().trim().to_owned())
    }

    fn failed(&self) {
        let failures = self
            .failures
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);
        if failures == TOO_MANY_FAILURES {
            tracing::error!(
                "Summarization compaction has failed {failures} consecutive times; graceful summary compaction may no longer be \
                 contributing."
            );
        }
    }
}

impl CompactionStrategy for SummarizationStrategy {
    fn name(&self) -> &'static str {
        "SummarizationStrategy"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            self.compact_with(messages, &CompactionContext::default())
                .await
        })
    }

    fn compact_with<'a>(
        &'a self,
        messages: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let mut scope = Scope::open(messages);
            let counter = context.counter(Some(self.tokenizer.as_ref()));
            let mut groups = Groups::of(scope.list(), counter);
            if let Some((old, summary)) = self.write(&groups, self.threshold).await? {
                groups.summarize_as(&old, summary, reason::SUMMARIZED);
            }
            let changed = groups.finish();
            scope.close();
            Ok(changed)
        })
    }

    fn prepare<'a>(
        &'a self,
        mut messages: MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<Option<PreparedCompaction>>> {
        Box::pin(async move {
            let mut ids: HashMap<String, usize> = HashMap::new();
            for entry in messages.entries() {
                if let Some(id) = entry.message.message_id.clone()
                    && !id.is_empty()
                {
                    *ids.entry(id).or_default() += 1;
                }
            }
            let mut scope = Scope::open(&mut messages);
            let counter = context.counter(Some(self.tokenizer.as_ref()));
            let groups = Groups::of(scope.list(), counter);
            // A message without an id can get another one from the run, when the list of a request is longer. Then the summary
            // would hide a message that it does not cover.
            let old = self.old_groups(&groups, self.threshold / 2);
            let old = old.iter().filter_map(|index| groups.get(*index));
            let mut old_ids: HashMap<&str, usize> = HashMap::new();
            for message in old.flat_map(|group| group.messages()) {
                let id = message.message_id.as_deref();
                let Some(id) = id.filter(|id| ids.contains_key(*id)) else {
                    tracing::warn!(
                        "Skipping the preparation of a summary: an old message has no id. Each run with compaction gives ids to its \
                         messages."
                    );
                    return Ok(None);
                };
                *old_ids.entry(id).or_default() += 1;
            }
            // Such a summary never fits, so nobody asks the model for it.
            if old_ids
                .iter()
                .any(|(id, count)| ids.get(*id) != Some(count))
            {
                tracing::warn!(
                    "Skipping the preparation of a summary: a later message has the id of an old one."
                );
                return Ok(None);
            }
            let Some((old, summary)) = self.write(&groups, self.threshold / 2).await? else {
                return Ok(None);
            };
            let old = old.iter().filter_map(|index| groups.get(*index));
            let covers = old
                .flat_map(|group| group.entries())
                .filter(|entry| !entry.is_excluded())
                .filter_map(|entry| entry.message.message_id.clone());
            Ok(Some(PreparedCompaction::new(summary, covers.collect())))
        })
    }

    fn apply(&self, prepared: &PreparedCompaction, messages: &mut MessageList) -> bool {
        let mut scope = Scope::open(messages);
        if !prepared.fits(scope.list()) {
            return false;
        }
        let mut groups = Groups::of(scope.list(), Some(self.tokenizer.as_ref()));
        let Some(covered) = self.covered_groups(&groups, prepared) else {
            return false;
        };
        let mut summary = prepared.summary.clone();
        if summary.message_id.as_ref().is_none_or(String::is_empty) {
            summary = summary.with_id(summary_id(&groups));
        }
        groups.summarize_as(&covered, summary, reason::SUMMARIZED);
        let changed = groups.finish();
        scope.close();
        changed
    }

    fn tokenizer(&self) -> Option<Arc<dyn Tokenizer>> {
        Some(Arc::clone(&self.tokenizer))
    }
}

fn summary_id(groups: &Groups<'_>) -> String {
    format!("summary_{}", groups.messages())
}
