//! Compaction around a run: of the loaded context, and of the stored history.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::transcript::{
    Entry, MessageKey, MessageList, Origin, Tokenizer, Transcript,
};
use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_core::{
    BoxFuture, Compaction, CompactionStrategy, ContextProvider, FinishedTurn, Turn, keys, share,
};
use serde_json::Value;

use crate::apply::{Phase, apply_compaction};
use crate::origins::ATTRIBUTION;
use crate::stored::{Part, StoredHistory};

/// Makes the loaded context smaller before a run, and the stored history after it.
///
/// Put it after the history in the list of providers. The step after a run works on a history that is in the state of the session,
/// and it deletes nothing: hidden messages stay in the store.
pub struct CompactionProvider {
    id: Arc<str>,
    history_id: String,
    before: Option<Arc<dyn CompactionStrategy>>,
    after: Option<Arc<dyn CompactionStrategy>>,
    tokenizer: Option<Arc<dyn Tokenizer>>,
}

impl Default for CompactionProvider {
    fn default() -> Self {
        Self {
            id: "compaction".into(),
            history_id: keys::HISTORY.to_owned(),
            before: None,
            after: None,
            tokenizer: None,
        }
    }
}

impl CompactionProvider {
    /// A provider without a strategy. It does nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the strategy for the loaded context, before the first model call.
    #[must_use]
    pub fn with_before(mut self, strategy: impl CompactionStrategy + 'static) -> Self {
        self.before = Some(share(strategy, |it| it));
        self
    }

    /// Sets the strategy for the stored history, after a run.
    #[must_use]
    pub fn with_after(mut self, strategy: impl CompactionStrategy + 'static) -> Self {
        self.after = Some(share(strategy, |it| it));
        self
    }

    /// Sets the counter for both strategies.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Arc<dyn Tokenizer>) -> Self {
        self.tokenizer = Some(tokenizer);
        self
    }

    /// Sets the id of this provider. The default is `compaction`.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self
    }

    /// Sets the id of the history in the state of the session. The default is `in_memory`.
    #[must_use]
    pub fn with_history_id(mut self, id: impl Into<String>) -> Self {
        self.history_id = id.into();
        self
    }

    async fn run(
        &self,
        transcript: &Transcript,
        strategy: &Arc<dyn CompactionStrategy>,
        phase: Phase,
    ) -> Result<MessageList> {
        let compaction = Compaction {
            strategy: Some(Arc::clone(strategy)),
            tokenizer: self.tokenizer.clone(),
        };
        let mut list = transcript.for_call();
        apply_compaction(&mut list, &compaction, phase).await?;
        Ok(list)
    }

    async fn compact_context(&self, turn: &mut Turn) -> Result<()> {
        let Some(strategy) = &self.before else {
            return Ok(());
        };
        if turn
            .context()
            .iter()
            .all(|(_, messages)| messages.is_empty())
        {
            return Ok(());
        }
        let mut transcript = Transcript::new();
        let mut sources: Sources = HashMap::new();
        for (source, messages) in turn.take_context() {
            for message in messages {
                let message = Arc::new(message);
                let origin = Origin::Context(Arc::clone(&source));
                let key = transcript.push(Arc::clone(&message), origin);
                sources.insert(key, (Arc::clone(&source), message));
            }
        }
        let list = self.run(&transcript, strategy, Phase::BeforeRun).await?;
        drop(transcript);
        let summaries = originals(list.entries(), &sources);

        let mut context: Vec<(Arc<str>, Vec<Message>)> = Vec::new();
        for entry in list
            .into_entries()
            .into_iter()
            .filter(|entry| !entry.is_excluded())
        {
            let known = entry.key().and_then(|key| sources.get(&key));
            let known = known.map(|(source, _)| Arc::clone(source));
            let is_new = known.is_none();
            let mut message = with_marks(entry);
            let source = known.unwrap_or_else(|| {
                let id = message.message_id.clone().unwrap_or_default();
                let originals = summaries.get(&id).map_or(&[][..], Vec::as_slice);
                let source = only_source(originals).unwrap_or(&self.id);
                turn.set_replaced(source, id, first_originals(turn, originals));
                Arc::clone(source)
            });
            if is_new {
                name_source(&mut message, &source);
            }
            match context.last_mut().filter(|(last, _)| *last == source) {
                Some((_, messages)) => messages.push(message),
                None => context.push((source, vec![message])),
            }
        }
        turn.set_context(context);
        Ok(())
    }

    async fn compact_history(&self, turn: &FinishedTurn) -> Result<()> {
        let session = &turn.session;
        let Some(strategy) = &self.after else {
            return Ok(());
        };
        let Some(mut stored) = StoredHistory::read(session, &self.history_id)? else {
            return Ok(());
        };
        let mut transcript = stored.transcript();
        let mut list = self.run(&transcript, strategy, Phase::AfterRun).await?;
        let mut summaries = originals(list.entries(), &stored.sources());
        transcript.apply(list.take_changes());
        drop(list);
        let parts = stored.parts(std::mem::take(transcript.entries_mut()));
        let mut new = Vec::new();
        for summary in parts.iter().filter_map(Part::summary) {
            let id = summary.message_id.as_deref();
            if let Some(originals) = id.and_then(|id| summaries.remove(id)) {
                let originals: Vec<_> = originals.into_iter().map(|(_, one)| one).collect();
                new.push((summary.clone(), originals));
            }
        }
        if !stored.replace(session, parts)? {
            tracing::warn!(
                "The stored history changed during its compaction, so it stays as it is."
            );
            return Ok(());
        }
        let mut new = new.iter();
        new.try_for_each(|(summary, originals)| turn.stored_summary(summary, originals))
    }
}

impl ContextProvider for CompactionProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::COMPACTION_PROVIDER);
        Box::pin(self.compact_context(turn))
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.compact_history(turn))
    }

    /// A loop still works with the history, so it changes only at the end.
    fn once_per_turn(&self) -> bool {
        true
    }
}

/// The message with its marks in the open properties, as a store and the next step read them.
pub(crate) fn with_marks(entry: Entry) -> Message {
    let mut message = Arc::unwrap_or_clone(entry.message);
    entry.marks.write(&mut message.additional_properties);
    message
}

/// Says from which provider a new message comes. A history saves only the providers that it knows.
fn name_source(message: &mut Message, source: &str) {
    let mark = message
        .additional_properties
        .entry(ATTRIBUTION)
        .or_insert_with(|| Value::Object(JsonMap::new()));
    if !mark.is_object() {
        *mark = Value::Object(JsonMap::new());
    }
    if let Value::Object(mark) = mark {
        mark.insert("source_id".to_owned(), Value::from(source));
    }
}

/// The messages of the context, each one with the id of its provider.
pub(crate) type Sources = HashMap<MessageKey, NamedMessage>;
pub(crate) type NamedMessage = (Arc<str>, Arc<Message>);

/// The provider of all these messages, when it is only one.
fn only_source(originals: &[NamedMessage]) -> Option<&Arc<str>> {
    let (first, _) = originals.first()?;
    let mut others = originals.iter();
    others.all(|(source, _)| source == first).then_some(first)
}

/// The messages that a provider gave. An original of this step can be a summary of an earlier one.
fn first_originals(turn: &Turn, originals: &[NamedMessage]) -> Vec<NamedMessage> {
    let mut first = Vec::with_capacity(originals.len());
    for (source, message) in originals {
        match turn.replaced(source, message) {
            // Nobody knows the origin of a part, so nobody knows it of the whole.
            Some([]) => return Vec::new(),
            Some(earlier) => first.extend(earlier.iter().cloned()),
            None => first.push((Arc::clone(source), Arc::clone(message))),
        }
    }
    first
}

/// For each new summary all messages that it replaces, also through other new summaries.
///
/// A summary with an unknown source is not here: its text must not go into the history of another provider.
fn originals(entries: &[Entry], sources: &Sources) -> HashMap<String, Vec<NamedMessage>> {
    let mut replaced: HashMap<&str, Vec<&Entry>> = HashMap::new();
    for entry in entries {
        if let Some(summary) = entry
            .marks
            .group
            .as_ref()
            .and_then(|group| group.summarized_by.as_deref())
        {
            replaced.entry(summary).or_default().push(entry);
        }
    }
    let mut found = HashMap::new();
    for summary in replaced.keys() {
        let mut messages = Vec::new();
        let mut seen = HashSet::new();
        let mut open = vec![*summary];
        let mut is_known = true;
        while let Some(id) = open.pop() {
            // Summaries that replace each other in a circle replace nothing that anybody knows.
            let entries = replaced.get(id).filter(|_| seen.insert(id));
            let Some(entries) = entries else {
                is_known = false;
                break;
            };
            for entry in entries {
                if let Some(message) = entry.key().and_then(|key| sources.get(&key)) {
                    messages.push(message.clone());
                } else if let Some(inner) = entry.message.message_id.as_deref() {
                    open.push(inner);
                }
            }
        }
        if is_known {
            found.insert((*summary).to_owned(), messages);
        }
    }
    found
}
