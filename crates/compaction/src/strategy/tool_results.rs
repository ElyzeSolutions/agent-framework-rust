//! Puts a short text in the place of old tool calls.

use std::collections::HashMap;
use std::sync::Arc;

use agent_framework_core::transcript::Tokenizer;
use agent_framework_core::types::{Content, ContentKind, Message};
use serde_json::Value;

use super::{Bounds, Pins, SharedTokenizer, bounded, group_strategy, older_tool_groups};
use crate::groups::{GroupRef, Groups};
use crate::links::{call_type, is_text_result};
use crate::pairs::{ContentPlace, call_result_pairs, content_at};
use crate::reason;
use crate::result_text::{NO_RESULT, contents_text, items_text, output_text, value_text};

const PREFIX: &str = "[Tool results: ";
const SUFFIX: &str = "]";
const CUT: &str = "... [truncated]";
/// The letters of the whole text.
const LIMIT: usize = 4096;

/// Writes the text that takes the place of a group.
type Writer = Arc<dyn Fn(&GroupRef<'_>) -> String + Send + Sync>;

/// Puts one short text with the results in the place of each old group of tool calls: `[Tool results: get_weather: sunny]`.
///
/// A group that waits for a result or for a person stays. Its call would lose its answer.
#[derive(Clone)]
pub struct ToolResultCompactionStrategy {
    keep_last: usize,
    writer: Option<Writer>,
    bounds: Bounds,
    pub(super) pins: Pins,
    pub(super) tokenizer: Option<SharedTokenizer>,
}

group_strategy!(ToolResultCompactionStrategy);
bounded!(ToolResultCompactionStrategy);

impl ToolResultCompactionStrategy {
    /// Keeps the newest groups of tool calls as they are. With 0 each finished call gets a short text.
    #[must_use]
    pub fn new(keep_last_tool_call_groups: usize) -> Self {
        Self {
            keep_last: keep_last_tool_call_groups,
            writer: None,
            bounds: Bounds::default(),
            pins: Pins::default(),
            tokenizer: None,
        }
    }

    /// Sets the counter for the conditions of [`when`](Self::when) and [`until`](Self::until). The default is an estimate.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Arc<dyn Tokenizer>) -> Self {
        self.tokenizer = Some(tokenizer);
        self
    }

    /// Writes the text of each group with a function of the program. It can use [`default_text`](Self::default_text) too.
    #[must_use]
    pub fn with_text(
        mut self,
        writer: impl Fn(&GroupRef<'_>) -> String + Send + Sync + 'static,
    ) -> Self {
        self.writer = Some(Arc::new(writer));
        self
    }

    /// The text that the strategy writes without a function of the program: `[Tool results: get_weather: sunny]`.
    #[must_use]
    pub fn default_text(group: &GroupRef<'_>) -> String {
        short_text(&results(group))
    }

    pub(super) fn keeping(mut self, keep_last_tool_call_groups: usize) -> Self {
        self.keep_last = keep_last_tool_call_groups;
        self
    }

    pub(super) fn decide(&self, groups: &mut Groups<'_>) {
        if !self.bounds.is_due(groups) {
            return;
        }
        for index in older_tool_groups(groups, self.keep_last, &self.pins) {
            if self.bounds.is_done(groups) {
                return;
            }
            let Some(group) = groups.get(index).filter(|group| !group.has_open_call()) else {
                continue;
            };
            let id = format!("tool_summary_{}", group.id());
            let text = match &self.writer {
                Some(writer) => writer(&group),
                None => Self::default_text(&group),
            };
            groups.summarize_all(&[index], id, text, reason::TOOL_RESULT);
        }
    }
}

impl Default for ToolResultCompactionStrategy {
    fn default() -> Self {
        Self::new(1)
    }
}

/// The visible results of a group, each with the name of its tool.
fn results(group: &GroupRef<'_>) -> Vec<String> {
    let visible = group.entries().filter(|entry| !entry.is_excluded());
    let messages: Vec<&Message> = visible.map(|entry| entry.message.as_ref()).collect();
    let contents = || messages.iter().flat_map(|message| &message.contents);
    // Two calls can have the same id of the provider. So each result of a function first gets the call that is its own.
    let own: HashMap<_, _> = call_result_pairs(&messages)
        .into_iter()
        .filter_map(|pair| {
            let call = content_at(&messages, pair.call)?.as_function_call()?;
            Some((pair.result, call.name.as_str()))
        })
        .collect();
    let names: HashMap<_, _> = contents()
        .filter_map(|content| {
            let (id, name) = match &content.kind {
                ContentKind::FunctionCall(call) => (&call.call_id, &call.name),
                ContentKind::McpCall(call) => (&call.call_id, &call.tool_name),
                ContentKind::SearchCall(call) => (&call.call_id, &call.tool_name),
                _ => return None,
            };
            Some(((call_type(content)?, id.as_str()), name.as_str()))
        })
        .filter(|((_, id), name)| !id.is_empty() && !name.is_empty())
        .collect();
    let labelled = |place: ContentPlace, content: &Content| {
        let (kind, id, text) = result(content)?;
        let name = own.get(&place).filter(|name| !name.is_empty());
        let text = match name.or_else(|| names.get(&(kind, id))) {
            Some(name) => format!("{name}: {text}"),
            None => text,
        };
        Some(text.trim().to_owned())
    };
    let texts = |(message, one): (usize, &&Message)| {
        if is_text_result(one) {
            return vec![one.text().trim().to_owned()];
        }
        let parts = one.contents.iter().enumerate();
        let parts = parts.filter_map(|(content, part)| {
            let place = ContentPlace { message, content };
            labelled(place, part)
        });
        parts.collect()
    };
    messages.iter().enumerate().flat_map(texts).collect()
}

/// The type of the call, its id, and the text of the result.
fn result(content: &Content) -> Option<(&'static str, &str, String)> {
    let none = || NO_RESULT.to_owned();
    Some(match &content.kind {
        ContentKind::FunctionResult(result) => {
            let text = result.result.as_ref().map(value_text);
            let items = || result.items.as_deref().map(items_text);
            let text = text.or_else(items).unwrap_or_else(none);
            ("function_call", &result.call_id, text)
        }
        ContentKind::McpResult(result) => {
            let text = result.output.as_ref().map(output_text);
            let text = text.unwrap_or_else(none);
            ("mcp_server_tool_call", &result.call_id, text)
        }
        ContentKind::SearchResult(result) => {
            let text = match (&result.result, &result.items) {
                (Some(result), _) if *result != Value::Null => value_text(result),
                (_, Some(items)) => contents_text(items),
                _ => none(),
            };
            ("search_tool_call", &result.call_id, text)
        }
        _ => return None,
    })
}

fn short_text(results: &[String]) -> String {
    let inner = if results.is_empty() {
        "no results".to_owned()
    } else {
        results.join("; ")
    };
    let room = LIMIT - PREFIX.len() - SUFFIX.len();
    if inner.chars().count() <= room {
        return format!("{PREFIX}{inner}{SUFFIX}");
    }
    let cut: String = inner.chars().take(room - CUT.len()).collect();
    format!("{PREFIX}{}{CUT}{SUFFIX}", cut.trim_end())
}
