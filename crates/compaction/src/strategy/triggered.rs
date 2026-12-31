//! Compaction that the model asks for.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::transcript::{Change, Entry, MessageKey, MessageList, Tokenizer};
use agent_framework_core::types::{Content, JsonMap, Message, Result};
use agent_framework_core::{BoxFuture, CompactionContext, CompactionStrategy, Tool};
use serde_json::{Value, json};

use super::require;
use crate::annotate::annotate;
use crate::groups::insert_all;
use crate::links::call_type;
use crate::pairs::{is_consumed, new_requests};
use crate::reason;
use crate::scope::Scope;

/// The mark on a call that started a compaction already.
pub const CONSUMED_KEY: &str = "_agent_compaction_trigger_consumed";

/// Runs another strategy only when the model asked for it with a tool.
///
/// Give [`tool`](Self::tool) to the agent too. The strategy runs before the next model call, one time for each request. It works
/// only when the program keeps the history: nobody here can make a history of the service smaller.
pub struct AgentTriggeredCompactionStrategy {
    strategy: Arc<dyn CompactionStrategy>,
    tool: Tool,
    hides_trigger: bool,
}

impl AgentTriggeredCompactionStrategy {
    /// Uses the tool of the strategy, or else a tool with the name `compact_context`.
    ///
    /// # Errors
    ///
    /// The tool of the strategy has no name.
    pub fn new(strategy: impl CompactionStrategy + 'static) -> Result<Self> {
        Self::shared(Arc::new(strategy))
    }

    /// The same for a strategy that others use too.
    ///
    /// # Errors
    ///
    /// The tool of the strategy has no name.
    pub fn shared(strategy: Arc<dyn CompactionStrategy>) -> Result<Self> {
        let tool = strategy
            .trigger_tool()
            .unwrap_or_else(|| request_tool("compact_context"));
        require(
            !tool.name().trim().is_empty(),
            "trigger tool name must not be empty.",
        )?;
        Ok(Self {
            strategy,
            tool,
            hides_trigger: false,
        })
    }

    /// Sets the name of the tool. A strategy with a tool of its own keeps that one.
    ///
    /// # Errors
    ///
    /// The name is empty.
    pub fn with_tool_name(mut self, name: impl Into<String>) -> Result<Self> {
        let name = name.into();
        require(!name.trim().is_empty(), "tool_name must not be empty.")?;
        if self.strategy.trigger_tool().is_none() {
            self.tool = self.tool.change(|spec| spec.name = name);
        }
        Ok(self)
    }

    /// A person must agree before the tool runs. A strategy with a tool of its own decides this itself.
    #[must_use]
    pub fn needs_approval(mut self) -> Self {
        if self.strategy.trigger_tool().is_none() {
            self.tool = self.tool.needs_approval();
        }
        self
    }

    /// Chooses whether the call that asked goes too. The default is no, so the model sees that its request was served.
    ///
    /// A call side by side with other calls always stays.
    #[must_use]
    pub fn exclude_trigger(mut self, hides: bool) -> Self {
        self.hides_trigger = hides;
        self
    }

    /// The tool for the agent.
    #[must_use]
    pub fn tool(&self) -> &Tool {
        &self.tool
    }

    async fn run(&self, list: &mut MessageList, context: &CompactionContext) -> Result<bool> {
        annotate(list, None);
        let Some(request) = Request::find(list.entries(), self.tool.name()) else {
            return Ok(false);
        };
        request.consume(list);
        let original = list.entries().to_vec();
        for place in request.hidden() {
            if let Some(entry) = list.entries_mut().get_mut(place) {
                // The other strategy must not see it, also when a program keeps it. `show_again` gives the pin back.
                entry.marks.pinned = false;
                entry.marks.exclude(reason::TRIGGER);
            }
        }
        // On an error the caller puts the old list back, so the request is still open.
        let changed = self.strategy.compact_with(list, context).await?;
        // The own group of the request is hidden here, so each visible message is another one.
        let hides_trigger = self.hides_trigger && request.can_go && list.visible().next().is_some();
        let shown = request
            .hidden()
            .filter(|place| !hides_trigger || !request.group.contains(place));
        show_again(list.entries_mut(), &original, &shown.collect());
        Ok(changed || hides_trigger)
    }
}

/// What the newest group asks for.
struct Request {
    /// The messages of the newest visible group.
    group: Vec<usize>,
    /// The messages of older requests. They take no place in "keep the last N groups".
    older: Vec<usize>,
    /// The calls that ask: the message and the content.
    calls: Vec<(usize, usize)>,
    /// The group has no other tool call, and no program keeps it.
    can_go: bool,
}

impl Request {
    fn find(entries: &[Entry], tool: &str) -> Option<Self> {
        let id = |entry: &Entry| entry.marks.group.as_ref().map(|group| group.id.clone());
        let newest = entries
            .iter()
            .rev()
            .filter(|entry| !entry.is_excluded())
            .find_map(id)?;
        let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
        for (place, entry) in entries.iter().enumerate() {
            if let Some(group) = &entry.marks.group {
                groups.entry(&group.id).or_default().push(place);
            }
        }
        let group = groups.remove(newest.as_str())?;
        let visible: Vec<_> = group
            .iter()
            .copied()
            .filter(|place| is_visible(entries, *place))
            .collect();
        let messages: Vec<&Message> = visible
            .iter()
            .filter_map(|place| Some(entries.get(*place)?.message.as_ref()))
            .collect();
        let calls: Vec<_> = new_requests(&messages, tool)
            .into_iter()
            .filter_map(|pair| Some((*visible.get(pair.call.message)?, pair.call.content)))
            .collect();
        if calls.is_empty() {
            return None;
        }
        let older = groups.into_values().filter(|group| {
            let visible: Vec<_> = group
                .iter()
                .copied()
                .filter(|place| is_visible(entries, *place))
                .collect();
            let mut contents = contents(entries, &visible);
            contents.any(|content| is_call_of(content, tool) && is_consumed(content))
                && has_only_calls_of(entries, &visible, tool)
        });
        let mut older: Vec<_> = older.flatten().collect();
        older.sort_unstable();
        let is_pinned = |place: &usize| entries.get(*place).is_some_and(|entry| entry.marks.pinned);
        Some(Self {
            can_go: has_only_calls_of(entries, &group, tool) && !group.iter().any(is_pinned),
            older,
            calls,
            group,
        })
    }

    fn hidden(&self) -> impl Iterator<Item = usize> {
        self.group.iter().chain(&self.older).copied()
    }

    /// Marks the calls, so each one is served one time only.
    fn consume(&self, list: &mut MessageList) {
        let mut messages = HashSet::new();
        for (place, content) in &self.calls {
            let Some(entry) = list.entries_mut().get_mut(*place) else {
                continue;
            };
            let message = Arc::make_mut(&mut entry.message);
            if let Some(call) = message.contents.get_mut(*content) {
                call.additional_properties
                    .insert(CONSUMED_KEY.to_owned(), Value::Bool(true));
                messages.insert(*place);
            }
        }
        for place in messages {
            // The run must not learn a text that is for this call only.
            let Some(entry) = list
                .entries()
                .get(place)
                .filter(|entry| !entry.is_changed())
            else {
                continue;
            };
            if let Some(key) = entry.key() {
                let message = Arc::clone(&entry.message);
                list.record(Change::Message { key, message });
            }
        }
    }
}

fn is_visible(entries: &[Entry], place: usize) -> bool {
    entries.get(place).is_some_and(|entry| !entry.is_excluded())
}

fn contents<'a>(entries: &'a [Entry], places: &'a [usize]) -> impl Iterator<Item = &'a Content> {
    places
        .iter()
        .filter_map(|place| entries.get(*place))
        .flat_map(|entry| &entry.message.contents)
}

fn is_call_of(content: &Content, tool: &str) -> bool {
    content
        .as_function_call()
        .is_some_and(|call| call.name == tool)
}

fn has_only_calls_of(entries: &[Entry], places: &[usize], tool: &str) -> bool {
    let mut calls = contents(entries, places)
        .filter(|content| call_type(content).is_some())
        .peekable();
    calls.peek().is_some() && calls.all(|call| is_call_of(call, tool))
}

/// The identity of a message during one strategy.
#[derive(PartialEq, Eq, Hash)]
enum Identity {
    Run(MessageKey),
    Id(Option<String>),
}

fn identity(entry: &Entry) -> Identity {
    entry.key().map_or_else(
        || Identity::Id(entry.message.message_id.clone()),
        Identity::Run,
    )
}

/// Gives the messages at these places of the old list their old marks. A strategy can remove a message from the list; then it
/// comes back before the next old message that is still there, or else after the last one.
fn show_again(entries: &mut Vec<Entry>, original: &[Entry], places: &HashSet<usize>) {
    let present: HashMap<_, _> = entries
        .iter()
        .enumerate()
        .map(|(place, entry)| (identity(entry), place))
        .collect();
    let present: Vec<_> = original
        .iter()
        .map(|entry| present.get(&identity(entry)).copied())
        .collect();
    let last = present
        .iter()
        .rev()
        .flatten()
        .next()
        .map_or(entries.len(), |last| last + 1);
    let mut missing = Vec::new();
    let mut next = last;
    for (place, old) in original.iter().enumerate().rev() {
        let now = present.get(place).copied().flatten();
        next = now.unwrap_or(next);
        if !places.contains(&place) {
            continue;
        }
        if let Some(entry) = now.and_then(|now| entries.get_mut(now)) {
            entry.marks.pinned = old.marks.pinned;
            entry.marks.excluded = old.marks.excluded;
            entry
                .marks
                .exclude_reason
                .clone_from(&old.marks.exclude_reason);
        } else {
            missing.push((next, old.clone()));
        }
    }
    missing.reverse();
    insert_all(entries, missing);
}

/// The tool that only says that the model wants compaction.
fn request_tool(name: &str) -> Tool {
    let description = "Request that the configured context compaction strategy run before the next model call. Call this tool by \
                       itself, after any other tool calls whose results should be eligible for compaction; do not call it in \
                       parallel with other tools.";
    let schema = json!({
        "type": "object",
        "properties": {
            "reason": {
                "type": "string",
                "description": "Why the agent is requesting compaction before the next model call.",
            },
        },
        "additionalProperties": false,
    });
    Tool::with_schema(
        name,
        description,
        schema,
        |arguments: JsonMap, _| async move {
            let answer = "Compaction requested. The configured strategy will run before the next model call.";
            match arguments
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
            {
                Some(reason) if !reason.is_empty() => format!("{answer} Reason: {reason}"),
                _ => answer.to_owned(),
            }
        },
    )
}

impl CompactionStrategy for AgentTriggeredCompactionStrategy {
    fn name(&self) -> &'static str {
        "AgentTriggeredCompactionStrategy"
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
            let changed = self.run(scope.list(), context).await?;
            scope.close();
            Ok(changed)
        })
    }

    fn tokenizer(&self) -> Option<Arc<dyn Tokenizer>> {
        self.strategy.tokenizer()
    }

    fn requires_client_managed_history(&self) -> bool {
        true
    }

    fn trigger_tool(&self) -> Option<Tool> {
        Some(self.tool.clone())
    }
}
