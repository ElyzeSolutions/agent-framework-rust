//! The answer as a whole: its ids, its state, its usage and why it ended.

use std::fmt;

use agent_framework_core::types::{
    ChatResponseUpdate, Content, ContinuationToken, FinishReason, JsonMap, MergeMode,
    OperationState, Raw, UsageDetails,
};
use agent_framework_transport::{HeaderNames, request_id};
use http::HeaderMap;
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use serde_json::value::RawValue;

use super::errors::{ServiceError, error_of};
use super::json::Fields;
use super::repair::or_absent;

/// Facts about an answer that have no place in the types of the framework.
///
/// They are in the raw value of an answer that ended, streamed or whole: `AnswerFacts::of(&response.raw)`.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct AnswerFacts {
    /// The last state, for example `completed`, `incomplete`, `failed` or `cancelled`.
    pub status: Option<String>,
    /// Why the answer is not complete, for example `max_output_tokens`.
    pub incomplete_reason: Option<String>,
    /// Why the answer failed. An answer with the state `failed` is no error of the call.
    pub error: Option<ServiceError>,
    /// The headers of the answer.
    pub headers: HeaderMap,
}

/// A header can hold a cookie, so only the names are shown.
impl fmt::Debug for AnswerFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnswerFacts")
            .field("status", &self.status)
            .field("incomplete_reason", &self.incomplete_reason)
            .field("error", &self.error)
            .field("headers", &HeaderNames(&self.headers))
            .finish()
    }
}

impl AnswerFacts {
    /// Only the headers.
    pub(crate) fn with(headers: HeaderMap) -> Self {
        Self {
            headers,
            ..Self::default()
        }
    }

    /// The facts in a raw value.
    #[must_use]
    pub fn of(raw: &Raw) -> Option<&Self> {
        raw.all().last()
    }

    /// The id of the request in the logs of the service.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        request_id(&self.headers)
    }
}

/// The fields of an answer that this crate reads. `I` is what it needs of each output item.
///
/// The service sends the tools and the instructions of the request back, three times in one stream. They are skipped here without
/// a copy. A field of an odd type counts as absent.
#[derive(Deserialize)]
#[serde(bound = "I: serde::de::DeserializeOwned")]
pub(super) struct Reply<I> {
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) id: Option<String>,
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) status: Option<String>,
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) model: Option<String>,
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) output: Option<Vec<I>>,
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) metadata: Option<JsonMap>,
    pub(super) error: Option<Value>,
    #[serde(default, deserialize_with = "or_absent")]
    created_at: Option<f64>,
    usage: Option<Value>,
    conversation: Option<Value>,
    incomplete_details: Option<Value>,
    #[serde(default, deserialize_with = "or_absent")]
    store: Option<bool>,
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) background: Option<bool>,
}

/// An output item of which only the type matters.
///
/// Something that is no item has no type.
#[derive(Default)]
pub(super) struct ItemType {
    kind: Option<String>,
}

impl<'de> Deserialize<'de> for ItemType {
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        #[derive(Default, Deserialize)]
        struct Item {
            #[serde(rename = "type")]
            kind: Option<String>,
        }
        let text = <&RawValue>::deserialize(source)?.get();
        let Item { kind } = serde_json::from_str(text).unwrap_or_default();
        Ok(Self { kind })
    }
}

/// Gives the type of an output item.
pub(super) trait Kind {
    fn kind(&self) -> Option<&str>;
}

impl Kind for ItemType {
    fn kind(&self) -> Option<&str> {
        self.kind.as_deref()
    }
}

impl Kind for Value {
    fn kind(&self) -> Option<&str> {
        self.text("type")
    }
}

impl<I: Kind> Reply<I> {
    /// The work goes on, and a caller can ask for the answer later.
    pub(super) fn is_running(&self) -> bool {
        matches!(self.status.as_deref(), Some("in_progress" | "queued"))
    }

    fn has_ended(&self) -> bool {
        let status = self.status.as_deref();
        matches!(
            status,
            Some("completed" | "failed" | "incomplete" | "cancelled")
        )
    }

    /// The conversation that the next request continues. There is none when the service does not keep the answer.
    pub(super) fn conversation_id(&self, store: Option<bool>) -> Option<String> {
        if store == Some(false) || self.store == Some(false) {
            return None;
        }
        let conversation = self
            .conversation
            .as_ref()
            .and_then(|value| value.name("id"));
        conversation.or_else(|| self.id.clone())
    }

    /// The token that continues this answer.
    pub(super) fn token(&self) -> Option<ContinuationToken> {
        self.id.as_deref().map(token)
    }

    pub(super) fn created_at(&self) -> Option<String> {
        utc(self.created_at?)
    }

    fn incomplete_reason(&self) -> Option<&str> {
        self.incomplete_details.as_ref()?.text("reason")
    }

    pub(super) fn finish_reason(&self) -> Option<FinishReason> {
        match self.incomplete_reason() {
            Some("content_filter") => return Some(FinishReason::CONTENT_FILTER),
            Some("max_output_tokens") => return Some(FinishReason::LENGTH),
            _ => {}
        }
        if self.status.as_deref() != Some("completed") {
            return None;
        }
        let is_call = |item: &I| matches!(item.kind(), Some("function_call" | "computer_call"));
        let calls = self.output.iter().flatten().any(is_call);
        Some(if calls {
            FinishReason::TOOL_CALLS
        } else {
            FinishReason::STOP
        })
    }

    pub(super) fn usage(&self) -> Option<UsageDetails> {
        read_usage(self.usage.as_ref()?)
    }

    pub(super) fn facts(&self, headers: &HeaderMap) -> AnswerFacts {
        AnswerFacts {
            status: self.status.clone(),
            incomplete_reason: self.incomplete_reason().map(str::to_owned),
            error: self.error.as_ref().map(error_of),
            headers: headers.clone(),
        }
    }

    /// Fills the update of an event that carries the answer.
    pub(super) fn describe(
        self,
        update: &mut ChatResponseUpdate,
        stage: Stage,
        store: Option<bool>,
        headers: &HeaderMap,
    ) {
        update.conversation_id = self.conversation_id(store);
        // An answer can be complete in its first event already. Then no other event may come.
        let has_ended = stage == Stage::Ended || self.has_ended();
        if has_ended {
            update.operation_state = Some(OperationState::Terminal);
            update.raw.append(Raw::new(self.facts(headers)));
        } else if stage == Stage::Running || self.is_running() {
            update.continuation_token = self.token();
        }
        if has_ended {
            update.created_at = self.created_at();
            update.finish_reason = self.finish_reason();
            let usage = self.usage().map(Content::usage);
            // The service counts the whole answer, so this is the total and not one more part of it.
            let usage = usage.map(|usage| usage.with_merge_mode(MergeMode::Replace));
            update.contents.extend(usage);
            update.model = self.model.or(update.model.take());
        }
        update.response_id = self.id;
    }
}

/// The token that continues the answer with this id.
pub(super) fn token(id: &str) -> ContinuationToken {
    let id = ("response_id".to_owned(), id.into());
    ContinuationToken(JsonMap::from_iter([id]))
}

/// What an event says about the answer that it carries.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    /// The state is in the answer itself.
    Created,
    /// The work goes on.
    Running,
    /// This is the last event.
    Ended,
}

fn read_usage(usage: &Value) -> Option<UsageDetails> {
    let mut details = UsageDetails::new();
    let mut set = |names: &[&'static str], count: Option<i64>| {
        for name in names {
            if count.is_some() {
                details.set(*name, count);
            }
        }
    };
    let part = |key: &str, count| usage.field(key)?.number(count);
    set(&[UsageDetails::INPUT], usage.number("input_tokens"));
    set(&[UsageDetails::OUTPUT], usage.number("output_tokens"));
    set(&[UsageDetails::TOTAL], usage.number("total_tokens"));
    set(
        &[UsageDetails::CACHE_CREATION, "openai.cache_write_tokens"],
        part("input_tokens_details", "cache_write_tokens"),
    );
    set(
        &[UsageDetails::CACHE_READ, "openai.cached_input_tokens"],
        part("input_tokens_details", "cached_tokens"),
    );
    set(
        &[UsageDetails::REASONING, "openai.reasoning_tokens"],
        part("output_tokens_details", "reasoning_tokens"),
    );
    (!details.is_empty()).then_some(details)
}

/// A Unix time as `2001-09-09T01:46:40.000000Z`.
pub(crate) fn utc(seconds: f64) -> Option<String> {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a time outside of the range becomes the nearest one, and the check below refuses it"
    )]
    let micros = (seconds * 1e6).round() as i64;
    let (seconds, micros) = (micros.div_euclid(1_000_000), micros.rem_euclid(1_000_000));
    let (days, time) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // The civil calendar from a count of days: years start in March, so the leap day is the last day of a year.
    let shifted = days + 719_468;
    let (era, day_of_era) = (shifted.div_euclid(146_097), shifted.rem_euclid(146_097));
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12 + 1;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    if !(1..=9999).contains(&year) {
        return None;
    }
    let (hour, minute, second) = (time / 3_600, time / 60 % 60, time % 60);
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{micros:06}Z"
    ))
}
