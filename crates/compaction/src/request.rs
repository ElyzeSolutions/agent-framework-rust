//! Counts a complete request and fits it into a budget.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use agent_framework_core::transcript::{Entry, Tokenizer};
use agent_framework_core::types::{
    Error, ErrorKind, JsonMap, Letters, Message, Result, spaced_json,
};
use agent_framework_core::{
    ChatOptions, ChatRequest, ClientInfo, Compaction, CompactionContext, CompactionStrategy,
    Instructions, ResponseFormat, Tool, ToolRunner, ToolVisibility,
};
use serde_json::Value;

use crate::annotate::visible_tokens;
use crate::apply::{Phase, apply_compaction_with};
use crate::scope::Scope;
use crate::token_text::token_text;
use crate::whole::annotate_whole;

/// The id that means "the program keeps the history here".
const LOCAL_HISTORY: &str = "agent_framework_local_history_persistence";

/// The tokens of the parts of a request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RequestTokens {
    /// The visible messages.
    pub messages: u64,
    /// The instructions.
    pub instructions: u64,
    /// The names, descriptions and schemas of the tools.
    pub tools: u64,
    /// The schema of the answer.
    pub answer_format: u64,
}

impl RequestTokens {
    /// All parts together.
    #[must_use]
    pub fn total(&self) -> u64 {
        let parts = [self.instructions, self.tools, self.answer_format];
        parts.into_iter().fold(self.messages, u64::saturating_add)
    }
}

/// Counts a complete request, not only its messages.
///
/// It counts each message and each tool one time and remembers the number, so a long run with many tools stays fast.
pub struct RequestCounter {
    tokenizer: Arc<dyn Tokenizer>,
    per_item: u64,
    has_tool_search: bool,
    tools: Mutex<HashMap<ToolKey, (Weak<Value>, u64)>>,
    /// The place of a message, and its tokens. A count in the list can be the one of another tokenizer.
    messages: Mutex<HashMap<usize, (Weak<Message>, u64)>>,
}

/// The place of the schema, and a number for the name and the description.
type ToolKey = (usize, u64);

/// A request that does not fit. It is the detail of the error of [`RequestCounter::fit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct OverBudget {
    /// The tokens of the smallest request that was possible.
    pub tokens: RequestTokens,
    /// The tokens that are allowed.
    pub limit: u64,
}

impl RequestCounter {
    /// Counts with this tokenizer.
    pub fn new(tokenizer: Arc<dyn Tokenizer>) -> Self {
        Self {
            tokenizer,
            per_item: 0,
            has_tool_search: false,
            tools: Mutex::default(),
            messages: Mutex::default(),
        }
    }

    /// Adds tokens for each message, each tool, the instructions and the schema of the answer. Some services need them.
    #[must_use]
    pub fn with_tokens_per_item(mut self, tokens: u64) -> Self {
        self.per_item = tokens;
        self
    }

    /// The service searches for deferred tools itself, so they take no place in the request.
    #[must_use]
    pub fn with_tool_search(mut self) -> Self {
        self.has_tool_search = true;
        self
    }

    /// Counts the request. The messages get the counts of this counter, also when another tokenizer counted them before, and the run
    /// learns them.
    pub fn count(&self, request: &mut ChatRequest) -> RequestTokens {
        let mut scope = Scope::open(&mut request.messages);
        annotate_whole(scope.list(), None);
        self.count_messages(scope.list().entries_mut());
        let visible = u64::try_from(scope.list().visible().count()).unwrap_or(u64::MAX);
        let messages =
            visible_tokens(scope.list()).saturating_add(visible.saturating_mul(self.per_item));
        scope.close();
        let options = &request.options;
        RequestTokens {
            messages,
            instructions: options
                .instructions
                .as_ref()
                .map_or(0, |instructions| self.instructions(instructions)),
            tools: self.tools(&options.tools),
            answer_format: options
                .response_format
                .as_ref()
                .map_or(0, |format| self.answer_format(format)),
        }
    }

    /// Makes a request smaller, one strategy after the other, until it fits. It counts again after each one.
    ///
    /// # Errors
    ///
    /// The error of a strategy, unchanged. Or the request does not fit after the last strategy: the kind is
    /// [`ErrorKind::ChatClientInvalidRequest`] and the detail is [`OverBudget`]. Do not send it.
    pub async fn fit(
        &self,
        request: &mut ChatRequest,
        limit: u64,
        steps: &[Arc<dyn CompactionStrategy>],
    ) -> Result<RequestTokens> {
        let mut tokens = self.count(request);
        for step in steps {
            if tokens.total() <= limit {
                break;
            }
            let compaction = Compaction {
                strategy: Some(Arc::clone(step)),
                tokenizer: Some(Arc::clone(&self.tokenizer)),
            };
            let mut context = CompactionContext::new(request.call.clone());
            context.token_limit = Some(limit);
            // The tokens per message count here too, because a strategy does not know them.
            context.fixed_tokens = tokens
                .total()
                .saturating_sub(visible_tokens(&request.messages));
            if apply_compaction_with(&mut request.messages, &compaction, Phase::InRun, &context)
                .await?
                .changed
            {
                tokens = self.count(request);
            }
        }
        if tokens.total() <= limit {
            return Ok(tokens);
        }
        let text = format!(
            "The request has {} tokens, and {limit} are allowed.",
            tokens.total()
        );
        Err(Error::new(ErrorKind::ChatClientInvalidRequest, text)
            .with_detail(OverBudget { tokens, limit }))
    }

    fn count_messages(&self, entries: &mut [Entry]) {
        let mut known = self.messages.lock().unwrap_or_else(PoisonError::into_inner);
        for entry in &mut *entries {
            let message = &entry.message;
            // The weak pointer keeps the place, so no other message can come to it.
            let make = || {
                let tokens = self.tokenizer.count(&token_text(message));
                (Arc::downgrade(message), tokens)
            };
            let place = Arc::as_ptr(message) as usize;
            let tokens = known.entry(place).or_insert_with(make).1;
            if let Some(group) = &mut entry.marks.group {
                group.token_count = Some(tokens);
            }
        }
        if known.len() > 2 * entries.len() + 64 {
            known.retain(|_, (message, _)| message.strong_count() > 0);
        }
    }

    fn json(&self, value: &Value) -> u64 {
        self.tokenizer
            .count(&spaced_json(value, Letters::Unicode, false))
    }

    fn instructions(&self, instructions: &Instructions) -> u64 {
        let tokens = match instructions {
            _ if instructions.is_empty() => return 0,
            Instructions::Text(text) => self.tokenizer.count(text),
            Instructions::Parts(parts) => parts.iter().map(|part| self.json(part)).sum(),
        };
        tokens + self.per_item
    }

    fn answer_format(&self, format: &ResponseFormat) -> u64 {
        let tokens = match format {
            ResponseFormat::Text => return 0,
            ResponseFormat::JsonSchema(format) => {
                let description = format
                    .description
                    .as_ref()
                    .map_or(0, |text| self.tokenizer.count(text));
                self.json(&format.schema) + description
            }
            ResponseFormat::Other(format) => self.json(&Value::Object(format.clone())),
            _ => 0,
        };
        tokens + self.per_item
    }

    fn tools(&self, tools: &[Tool]) -> u64 {
        let mut known = self.tools.lock().unwrap_or_else(PoisonError::into_inner);
        let mut total = 0;
        for tool in tools {
            let spec = tool.spec();
            if self.has_tool_search && spec.visibility == ToolVisibility::Deferred {
                continue;
            }
            let mut text = DefaultHasher::new();
            (&spec.name, &spec.description).hash(&mut text);
            let count = |schema: &Value| {
                let texts = [spec.name.as_str(), spec.description.as_str()];
                let texts = texts.into_iter().filter(|text| !text.is_empty());
                self.json(schema) + texts.map(|text| self.tokenizer.count(text)).sum::<u64>()
            };
            total += self.per_item;
            total += if let ToolRunner::Service(json) = tool.runner() {
                self.json(&Value::Object(JsonMap::clone(json)))
            } else {
                // The weak pointer keeps the place, so no other schema can come to it.
                let key = (Arc::as_ptr(&spec.parameters) as usize, text.finish());
                let make = || (Arc::downgrade(&spec.parameters), count(&spec.parameters));
                known.entry(key).or_insert_with(make).1
            };
        }
        // Tools that a program makes new for each run must not fill the memory.
        if known.len() > 2 * tools.len() + 64 {
            known.retain(|_, (schema, _)| schema.strong_count() > 0);
        }
        total
    }
}

/// Checks that a strategy can work: some strategies need a history that the program keeps.
///
/// # Errors
///
/// The service keeps the conversation, or the options continue one that it keeps.
pub fn check_history_is_local(
    strategy: &dyn CompactionStrategy,
    client: &ClientInfo,
    options: &ChatOptions,
) -> Result<()> {
    if !strategy.requires_client_managed_history() {
        return Ok(());
    }
    let extra_store = || options.extra.get("store").filter(|store| !store.is_null());
    let stores = match (options.store, extra_store()) {
        (Some(store), _) => store,
        (None, Some(store)) => *store != Value::Bool(false),
        (None, None) => client.stores_by_default,
    };
    let is_remote = |id: &str| !id.is_empty() && id != LOCAL_HISTORY;
    let continues = options.conversation_id.as_deref().is_some_and(is_remote)
        || std::iter::once(&"conversation_id")
            .chain(client.continuation_options)
            .any(|name| match options.extra.get(*name) {
                None | Some(Value::Null) => false,
                Some(Value::String(id)) if *name == "conversation_id" => is_remote(id),
                Some(value) => value.as_str() != Some(""),
            });
    if stores || continues {
        let text = "Agent-triggered compaction requires client-managed history. Set store=False and do not use a \
                    service-managed continuation option.";
        return Err(Error::new(ErrorKind::ChatClientInvalidRequest, text));
    }
    Ok(())
}
