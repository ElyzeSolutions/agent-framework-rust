//! Texts, refusals and reasoning.

use std::borrow::Cow;
use std::sync::Arc;

use agent_framework_core::types::{
    Annotation, Content, JsonMap, MergeMode, OtherContent, ReasoningContent, TextPlace,
    get_property, with_property,
};
use serde_json::{Value, json};

use super::items::unknown_name;
use super::json::{Fields, Props, part_id, raw};

/// The place of a text in the answer: the message and the number of the part.
#[derive(Clone, Copy)]
pub(super) struct Place<'a> {
    pub(super) item_id: Option<&'a str>,
    pub(super) index: Option<i64>,
    /// The number of the message in the answer.
    pub(super) output: Option<i64>,
}

impl<'a> Place<'a> {
    /// The place that an event names.
    pub(super) fn of(event: &'a Value) -> Self {
        Self {
            item_id: event.text("item_id"),
            index: event.number("content_index"),
            output: event.number("output_index"),
        }
    }

    /// A part of the item that an event brings.
    pub(super) fn of_item(event: &Value, item: &'a Value, index: Option<i64>) -> Self {
        Self {
            item_id: item.text("id"),
            index,
            output: event.number("output_index"),
        }
    }

    /// True when a later content can find this text again.
    pub(super) fn is_known(self) -> bool {
        self.item_id.is_some_and(|id| !id.is_empty()) && self.index.is_some()
    }

    /// What tells this message from the others. Some services send no ids.
    pub(super) fn key(self) -> Cow<'a, str> {
        match self.item_id.filter(|id| !id.is_empty()) {
            Some(id) => id.into(),
            None => format!("\0{}", self.output.unwrap_or_default()).into(),
        }
    }

    /// The place for a program that shows the text live.
    pub(super) fn for_reader(self, is_done: bool) -> Option<TextPlace> {
        let id = self.item_id.filter(|id| !id.is_empty())?;
        let place = TextPlace::new(id, u32::try_from(self.index?).ok()?);
        Some(if is_done { place.done() } else { place })
    }

    fn props(self) -> JsonMap {
        let (Some(item_id), Some(index)) = (self.item_id, self.index) else {
            return JsonMap::new();
        };
        Props::default()
            .ours("item_id", item_id)
            .ours("content_index", index)
            .build()
    }
}

/// A part of a streamed text. `logprobs` are the probabilities of its tokens.
pub(super) fn text_part(
    text: String,
    mode: MergeMode,
    place: Place<'_>,
    logprobs: Option<&Value>,
) -> Content {
    let mut content = Content::text(text).with_merge_mode(mode);
    content.additional_properties = place.props();
    add_logprobs(&mut content, logprobs);
    set_part_id(&mut content);
    content
}

/// A text without letters that brings the citations of a part. The text itself came before.
pub(super) fn citations(annotations: Vec<Annotation>, place: Place<'_>) -> Content {
    let mut content = text_part(String::new(), MergeMode::Append, place, None);
    content.annotations = Some(annotations);
    content
}

const OUTPUT_KIND: &str = "model_output_kind";

/// Marks a text as a refusal. A refusal is an answer of the model and no error.
pub(crate) fn refusal(mut content: Content) -> Content {
    let props = with_property(
        &content.additional_properties,
        "core",
        OUTPUT_KIND,
        "refusal",
    );
    content.additional_properties = props;
    content.with_property(OUTPUT_KIND, "refusal")
}

pub(super) fn is_refusal(content: &Content) -> bool {
    let kind = get_property(&content.additional_properties, "core", OUTPUT_KIND);
    kind.is_some_and(|kind| kind == "refusal")
}

pub(super) fn add_logprobs(content: &mut Content, logprobs: Option<&Value>) {
    if let Some(logprobs) = logprobs.filter(|value| value.is_array()) {
        let props = &content.additional_properties;
        let mut props = with_property(props, "openai", "logprobs", logprobs.clone());
        props.insert("logprobs".to_owned(), logprobs.clone());
        content.additional_properties = props;
    }
}

/// Gives a text or a reasoning the identity of its part.
fn set_part_id(content: &mut Content) {
    let props = &content.additional_properties;
    let Some(ours) = props.get("openai") else {
        return;
    };
    let index = ["summary_index", "content_index"]
        .into_iter()
        .find_map(|name| Some((name, ours.number(name)?)));
    if let (Some(item_id), Some((name, index))) = (ours.filled("item_id"), index) {
        let id = part_id(item_id, name, index);
        content.additional_properties = with_property(props, "core", "stream_part_id", id);
    }
}

/// Which text of a reasoning item a part is.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Thought {
    /// The reasoning itself.
    Full,
    /// A summary of it.
    Summary,
}

impl Thought {
    /// The field of an event with the number of the part.
    pub(super) fn index_name(self) -> &'static str {
        match self {
            Self::Full => "content_index",
            Self::Summary => "summary_index",
        }
    }

    fn props(self, item_id: Option<&str>, index: Option<i64>) -> Props {
        let props = Props::default().ours("item_id", item_id);
        match self {
            Self::Full => props
                .ours("content_index", index)
                .both("reasoning_text", true),
            Self::Summary => props.ours("summary_index", index),
        }
    }
}

/// A part of a streamed reasoning.
pub(super) fn reasoning_part(
    text: String,
    mode: MergeMode,
    thought: Thought,
    event: &Value,
) -> Content {
    let mut content = Content::from(ReasoningContent {
        id: event.name("item_id"),
        text: Some(text),
        ..ReasoningContent::default()
    })
    .with_merge_mode(mode);
    content.additional_properties = thought
        .props(event.text("item_id"), event.number(thought.index_name()))
        .build();
    set_part_id(&mut content);
    content
}

/// The parts of a reasoning item of a whole answer.
///
/// The signature of the service goes to the first part only, because it belongs to the item and is sent back once.
pub(super) fn whole_reasoning(item: &Arc<Value>) -> Vec<Content> {
    let mut contents = full_reasoning(item);
    for (index, summary) in (0..).zip(item.list("summary")) {
        contents.push(thought(item, summary, Thought::Summary, index));
    }
    if contents.is_empty() {
        contents.push(marker(item));
    }
    for later in contents.iter_mut().skip(1) {
        if let Some(body) = later.as_reasoning_mut() {
            body.protected_data = None;
        }
    }
    contents
}

/// The parts of a reasoning item at its start in a stream. Its summary comes in events of its own.
pub(super) fn started_reasoning(item: &Arc<Value>) -> Vec<Content> {
    let mut contents = full_reasoning(item);
    if contents.is_empty() {
        contents.push(marker(item));
    }
    contents
        .into_iter()
        .map(|content| content.with_merge_mode(MergeMode::Append))
        .collect()
}

/// The signature at the end of a streamed reasoning item. The text came before.
pub(super) fn ended_reasoning(item: &Arc<Value>) -> Option<Content> {
    item.filled("encrypted_content")?;
    let mut content = marker(item).with_merge_mode(MergeMode::Append);
    if let Some(body) = content.as_reasoning_mut() {
        body.status = None;
    }
    Some(content)
}

fn full_reasoning(item: &Arc<Value>) -> Vec<Content> {
    let parts = (0..).zip(item.list("content"));
    let mut contents: Vec<_> = parts
        .map(|(index, part)| thought(item, part, Thought::Full, index))
        .collect();
    for (content, summary) in contents.iter_mut().zip(item.list("summary")) {
        let props = &content.additional_properties;
        let mut props = with_property(props, "openai", "summary", summary.clone());
        props.insert("summary".to_owned(), summary.clone());
        content.additional_properties = props;
    }
    contents
}

/// One part of a reasoning item.
pub(super) fn thought(item: &Arc<Value>, part: &Value, kind: Thought, index: i64) -> Content {
    let text = part.as_str().or_else(|| part.text("text"));
    let mut content = reasoning(item, text.unwrap_or_default());
    content.additional_properties = kind.props(item.text("id"), Some(index)).build();
    set_part_id(&mut content);
    content
}

/// A reasoning without a visible text. It says that the calls after it belong to a reasoning, and it can have the signature.
fn marker(item: &Arc<Value>) -> Content {
    reasoning(item, "")
}

fn reasoning(item: &Arc<Value>, text: &str) -> Content {
    let mut content = Content::from(ReasoningContent {
        id: item.name("id"),
        text: Some(text.to_owned()),
        protected_data: item.name("encrypted_content"),
        status: item.status(),
    });
    content.raw = raw(item);
    content
}

/// Reads one citation. `number` is its place in a streamed text; a whole answer has none.
///
/// A streamed citation without a source is left out.
pub(super) fn annotation(source: &Value, number: Option<i64>) -> Option<Annotation> {
    let kind = source.kind();
    let mut props = JsonMap::new();
    let mut set = |key: &str, value: Option<&Value>| {
        if let Some(value) = value {
            props.insert(key.to_owned(), value.clone());
        }
    };
    set("annotation_index", number.map(Value::from).as_ref());
    let mut found = Annotation::citation();
    match kind {
        "file_path" | "file_citation" | "container_file_citation" => {
            let file_id = source.filled("file_id");
            if number.is_some() && file_id.is_none() {
                tracing::debug!(kind, "a citation without a file id is left out");
                return None;
            }
            if let Some(file_id) = file_id {
                found = found.with("file_id", file_id);
            }
            if kind != "file_path"
                && let Some(name) = source.text("filename")
            {
                found = found.with("url", name);
            }
            let key = if kind == "container_file_citation" {
                "container_id"
            } else {
                "index"
            };
            set(key, source.field(key));
        }
        "url_citation" => {
            let url = source.filled("url");
            if number.is_some() && url.is_none() {
                tracing::debug!(kind, "a citation without an address is left out");
                return None;
            }
            found = found.with("title", source.text("title").unwrap_or_default());
            if let Some(url) = url {
                found = found.with("url", url);
            }
            if number.is_some() {
                set("get_url", source.field("get_url"));
            }
        }
        _ => {
            tracing::debug!(kind, "a citation of an unknown type is left out");
            return None;
        }
    }
    if matches!(kind, "url_citation" | "container_file_citation")
        && let (Some(start), Some(end)) = (source.number("start_index"), source.number("end_index"))
    {
        let region = json!([{"type": "text_span", "start_index": start, "end_index": end}]);
        found = found.with("annotated_regions", region);
    }
    if !props.is_empty() {
        found = found.with("additional_properties", props);
    }
    Some(found)
}

/// The texts of a message of a whole answer.
pub(super) fn whole_message(item: &Arc<Value>) -> impl Iterator<Item = Content> {
    let parts = item.list("content").iter();
    parts.filter_map(|part| match part.kind() {
        "output_text" => {
            let mut content = Content::text(part.text("text").unwrap_or_default());
            add_logprobs(&mut content, part.field("logprobs"));
            let annotations = part.list("annotations");
            let annotations = annotations.iter().filter_map(|part| annotation(part, None));
            if !part.list("annotations").is_empty() {
                content.annotations = Some(annotations.collect());
            }
            Some(content)
        }
        "refusal" => {
            let text = part.text("refusal").unwrap_or_default();
            Some(refusal(Content::text(text)))
        }
        "" => None,
        _ => Some(unknown_part(part)),
    })
}

/// A part of a message that nobody knows keeps its place. It is in the property `openai.part`: a request cannot have it as an item.
pub(super) fn unknown_part(part: &Value) -> Content {
    let kind = part.kind();
    tracing::debug!(kind, "a part of a message of an unknown type");
    Content::from(OtherContent {
        type_name: unknown_name(kind),
        ..OtherContent::default()
    })
    .with_property("openai", json!({"part": part}))
}
