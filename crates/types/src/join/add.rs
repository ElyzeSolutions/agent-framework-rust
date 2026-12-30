//! Adds a later part to an earlier one.

use crate::content::{
    Arguments, Content, ContentKind, FunctionCall, MergeMode, ReasoningContent, TextContent,
};
use crate::{Error, ErrorKind, JsonMap, Result, merge_properties};

use super::runs;

impl Content {
    /// Adds a later part of the same item to this one.
    ///
    /// A later part with [`MergeMode::Replace`] takes the place of the text, the arguments, the counts or the list so far. For an
    /// open property that both have, this part wins; in the parts of a code interpreter the later one wins.
    ///
    /// # Errors
    ///
    /// This part stays as it was when the two do not join:
    /// - [`ErrorKind::AdditionMismatch`]: they are two different items. Keep both.
    /// - [`ErrorKind::Content`]: parts of this type never join, or they belong to two calls.
    /// - [`ErrorKind::InvalidType`]: they have different types, or one has its arguments as text and the other one as an object.
    pub fn join(&mut self, later: Self) -> Result<()> {
        self.check_join(&later)?;
        self.join_same(later);
        Ok(())
    }

    /// Says whether [`Content::join`] works.
    pub(super) fn check_join(&self, later: &Self) -> Result<()> {
        match (&self.kind, &later.kind) {
            (ContentKind::Text(_), ContentKind::Text(_))
            | (ContentKind::Usage(_), ContentKind::Usage(_)) => Ok(()),
            (ContentKind::Reasoning(first), ContentKind::Reasoning(second)) => {
                if differ(first.id.as_deref(), second.id.as_deref()) {
                    return Err(mismatch("Cannot join reasoning with different ids"));
                }
                let both_texts =
                    has_text(first.text.as_deref()) && has_text(second.text.as_deref());
                if both_texts && self.is_reasoning_text() != later.is_reasoning_text() {
                    return Err(mismatch(
                        "Cannot join a reasoning text with a reasoning summary",
                    ));
                }
                Ok(())
            }
            (ContentKind::FunctionCall(first), ContentKind::FunctionCall(second)) => {
                check_calls(first, second, later.merge_mode)
            }
            (ContentKind::CodeInterpreterCall(first), ContentKind::CodeInterpreterCall(second)) => {
                check_code(first.call_id.as_deref(), second.call_id.as_deref())
            }
            (
                ContentKind::CodeInterpreterResult(first),
                ContentKind::CodeInterpreterResult(second),
            ) => check_code(first.call_id.as_deref(), second.call_id.as_deref()),
            (first, second) if first.type_name() == second.type_name() => {
                let message = format!(
                    "Addition not supported for content type: {}",
                    first.type_name()
                );
                Err(Error::new(ErrorKind::Content, message))
            }
            (first, second) => {
                let (first, second) = (first.type_name(), second.type_name());
                let message = format!("Cannot add content of type '{first}' with type '{second}'");
                Err(Error::new(ErrorKind::InvalidType, message))
            }
        }
    }

    /// Adds a part of the same type, without the checks for two different items. The parts of one run have passed other checks.
    pub(super) fn join_same(&mut self, later: Self) {
        let replace = later.merge_mode == Some(MergeMode::Replace);
        let mut later_wins = false;
        match (&mut self.kind, later.kind) {
            (ContentKind::Text(first), ContentKind::Text(TextContent { text })) => {
                if replace {
                    first.text = text;
                } else {
                    push_text(&mut first.text, text);
                }
            }
            (ContentKind::Reasoning(first), ContentKind::Reasoning(second)) => {
                join_reasoning(first, second, replace);
            }
            (ContentKind::FunctionCall(first), ContentKind::FunctionCall(second)) => {
                join_calls(first, second, replace);
            }
            (ContentKind::Usage(first), ContentKind::Usage(second)) => {
                if replace {
                    first.usage_details = second.usage_details;
                } else {
                    first.usage_details += &second.usage_details;
                }
            }
            (ContentKind::CodeInterpreterCall(first), ContentKind::CodeInterpreterCall(second)) => {
                later_wins = true;
                keep_first(&mut first.call_id, second.call_id);
                join_items(&mut first.inputs, second.inputs, replace);
                take_later(&mut first.status, second.status);
            }
            (
                ContentKind::CodeInterpreterResult(first),
                ContentKind::CodeInterpreterResult(second),
            ) => {
                later_wins = true;
                keep_first(&mut first.call_id, second.call_id);
                join_items(&mut first.outputs, second.outputs, replace);
                take_later(&mut first.status, second.status);
            }
            // No caller gives two parts that cannot join.
            _ => return,
        }
        self.merge_mode = later.merge_mode;
        self.user_input_request = match &self.kind {
            ContentKind::FunctionCall(_) => self.user_input_request || later.user_input_request,
            ContentKind::CodeInterpreterCall(_) | ContentKind::CodeInterpreterResult(_) => {
                self.user_input_request
            }
            // Nobody can answer a text, a reasoning or a count.
            _ => false,
        };
        match (&mut self.annotations, later.annotations) {
            (Some(first), Some(mut second)) => first.append(&mut second),
            (first @ None, second) => *first = second,
            (Some(_), None) => {}
        }
        merge_properties(
            &mut self.additional_properties,
            later.additional_properties,
            later_wins,
        );
        merge_properties(&mut self.unknown, later.unknown, later_wins);
        self.raw.append(later.raw);
    }

    /// True for the full text of the reasoning, false for a summary. Only the presence of the key counts.
    pub(super) fn is_reasoning_text(&self) -> bool {
        let has = |properties: &JsonMap| properties.contains_key("reasoning_text");
        let named = self.additional_properties.get("openai");
        has(&self.additional_properties)
            || named.and_then(|named| named.as_object()).is_some_and(has)
    }
}

fn check_calls(first: &FunctionCall, second: &FunctionCall, mode: Option<MergeMode>) -> Result<()> {
    if differ(first.id.as_deref(), second.id.as_deref()) {
        return Err(mismatch("Cannot join function calls with different ids"));
    }
    if differ(Some(&first.call_id), Some(&second.call_id)) {
        let message = "Cannot join function calls with different call_ids";
        return Err(Error::new(ErrorKind::Content, message));
    }
    if let (Some(first), Some(second)) = (&first.arguments, &second.arguments)
        && mode != Some(MergeMode::Replace)
    {
        let same = matches!(
            (first, second),
            (Arguments::Text(_), Arguments::Text(_)) | (Arguments::Map(_), Arguments::Map(_))
        );
        if !same && !first.is_empty() && !second.is_empty() {
            let message = "Cannot join arguments that are text with arguments that are an object";
            return Err(Error::new(ErrorKind::InvalidType, message));
        }
    }
    if differ(first.server_name.as_deref(), second.server_name.as_deref()) {
        return Err(mismatch(
            "Cannot join function calls from different servers",
        ));
    }
    Ok(())
}

fn check_code(first: Option<&str>, second: Option<&str>) -> Result<()> {
    if differ(first, second) {
        return Err(mismatch(
            "Cannot join parts of a code interpreter with different call_ids",
        ));
    }
    Ok(())
}

fn join_reasoning(first: &mut ReasoningContent, second: ReasoningContent, replace: bool) {
    keep_first(&mut first.id, second.id);
    take_later(&mut first.status, second.status);
    if replace {
        first.text = second.text;
        first.protected_data = second.protected_data;
        return;
    }
    // An empty text stays an empty text: a signed reasoning without a text must go back to the provider with it.
    match (&mut first.text, second.text) {
        (Some(first), Some(second)) => push_text(first, second),
        (first @ None, second) => *first = second,
        (Some(_), None) => {}
    }
    take_later(&mut first.protected_data, second.protected_data);
}

fn join_calls(first: &mut FunctionCall, second: FunctionCall, replace: bool) {
    if replace || first.name.is_empty() {
        first.name = second.name;
    }
    if first.call_id.is_empty() {
        first.call_id = second.call_id;
    }
    let is_empty = |arguments: &Arguments| arguments.is_empty();
    if replace || first.arguments.as_ref().is_none_or(is_empty) {
        first.arguments = second.arguments;
    } else {
        match (&mut first.arguments, second.arguments) {
            (Some(Arguments::Text(first)), Some(Arguments::Text(second))) => {
                push_text(first, second);
            }
            (Some(Arguments::Map(first)), Some(Arguments::Map(second))) => first.extend(second),
            // One side is empty, or the check has refused the two.
            _ => {}
        }
    }
    keep_first(&mut first.id, second.id);
    keep_first(&mut first.server_name, second.server_name);
    take_later(&mut first.status, second.status);
    take_later(&mut first.exception, second.exception);
    first.hosted |= second.hosted;
    first.informational_only |= second.informational_only;
}

/// Joins the lists of a code interpreter. Lists of texts become one text.
fn join_items(first: &mut Option<Vec<Content>>, second: Option<Vec<Content>>, replace: bool) {
    let all_text = |items: &[Content]| items.iter().all(|item| item.as_text().is_some());
    match (first, second) {
        (Some(first), Some(mut second)) if !replace && !first.is_empty() => {
            let is_text = all_text(first) && all_text(&second);
            first.append(&mut second);
            if is_text {
                *first = runs::fold(std::mem::take(first)).into_iter().collect();
            }
        }
        (_, None) if !replace => {}
        (first, second) => *first = second,
    }
}

fn push_text(first: &mut String, second: String) {
    if first.is_empty() {
        *first = second;
    } else {
        first.push_str(&second);
    }
}

/// An empty id is no id. Without one, the later value counts, whatever it is.
fn keep_first(first: &mut Option<String>, second: Option<String>) {
    if !has_text(first.as_deref()) {
        *first = second;
    }
}

fn take_later(first: &mut Option<String>, second: Option<String>) {
    if second.is_some() {
        *first = second;
    }
}

fn has_text(text: Option<&str>) -> bool {
    text.is_some_and(|text| !text.is_empty())
}

/// True when both values are there and are not the same. An absent or empty value never makes a difference.
pub(super) fn differ(first: Option<&str>, second: Option<&str>) -> bool {
    has_text(first) && has_text(second) && first != second
}

fn mismatch(message: &str) -> Error {
    Error::new(ErrorKind::AdditionMismatch, message)
}
