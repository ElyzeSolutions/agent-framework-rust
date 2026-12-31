//! The texts of a streamed answer: what each one is for, where it belongs, and where it ends.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{
    Annotation, ChatResponseUpdate, Content, MergeMode, Phase, TextPlace,
};
use serde_json::Value;

use super::json::{Fields, is_said, take_text};
use super::text::{Place, annotation, citations, refusal, text_part, unknown_part};

/// Knows the texts of one answer that are out already.
#[derive(Default)]
pub(super) struct Texts {
    messages: HashMap<String, Known>,
    /// The citations that are out already: message, part, number.
    cited: HashSet<(String, i64, i64)>,
}

/// What is known about one message.
#[derive(Default)]
struct Known {
    phase: Option<Phase>,
    parts: HashMap<i64, Part>,
}

/// One text of a message.
#[derive(Default)]
struct Part {
    /// All letters so far. After the end nobody needs them.
    seen: String,
    has_logprobs: bool,
    is_done: bool,
}

/// What the end of a text brings.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// The end came before.
    Known,
    /// The reader has all letters. `true`: the probabilities of the tokens are out too.
    Same(bool),
    /// The whole text is not what came in parts, or nothing came.
    Other(MergeMode),
}

/// What one event says about a text.
#[derive(Default)]
pub(super) struct TextUpdate {
    contents: Vec<Content>,
    message_id: Option<String>,
    phase: Option<Phase>,
    place: Option<TextPlace>,
}

impl TextUpdate {
    /// Writes it into the update of the event.
    pub(super) fn fill(self, update: &mut ChatResponseUpdate) {
        update.contents = self.contents;
        update.message_id = self.message_id;
        update.phase = self.phase;
        update.place = self.place;
    }
}

impl Texts {
    /// A message starts. Its texts come later.
    pub(super) fn started(&mut self, event: &Value, item: &Value) {
        let message = Place::of_item(event, item, None);
        self.learn_phase(message, item);
    }

    /// The next letters of a text or of a refusal.
    pub(super) fn letters(&mut self, event: &mut Value, is_refusal: bool) -> TextUpdate {
        let text = take_text(event, "delta");
        let place = Place::of(event);
        let logprobs = event.field("logprobs");
        self.add(place, &text, logprobs);
        let content = text_part(text, MergeMode::Append, place, logprobs);
        self.update(place, vec![marked(content, is_refusal)])
    }

    /// The end of a text or of a refusal, with all letters. A reader gets them only when it does not have them.
    pub(super) fn ended(&mut self, event: &mut Value, is_refusal: bool) -> TextUpdate {
        let field = if is_refusal { "refusal" } else { "text" };
        let text = event.text(field).is_some().then(|| take_text(event, field));
        let place = Place::of(event);
        if !place.is_known() {
            self.reopen(place);
        }
        let ending = self.end(place, text.as_deref());
        if ending == Ending::Known {
            return TextUpdate::default();
        }
        let content = rest(ending, text, place, event.field("logprobs"));
        let content = content.map(|content| marked(content, is_refusal));
        self.update(place, content.into_iter().collect())
    }

    /// A part of a message starts. Mostly it is still empty.
    pub(super) fn part_started(&mut self, event: &Value) -> TextUpdate {
        let place = Place::of(event);
        let part = event.field("part").unwrap_or(&Value::Null);
        let Some((text, is_refusal)) = text_of(part) else {
            return TextUpdate::default();
        };
        let text = text.unwrap_or_default().to_owned();
        let logprobs = part.field("logprobs").filter(|_| !is_refusal);
        self.add(place, &text, logprobs);
        let mut content = text_part(text, MergeMode::Append, place, logprobs);
        content.annotations = self.new_citations(part.list("annotations"), place, 0);
        self.update(place, vec![marked(content, is_refusal)])
    }

    /// A part of a message ends. Mostly an event before it had the end of its text.
    pub(super) fn part_ended(&mut self, event: &Value) -> TextUpdate {
        let place = Place::of(event);
        let part = event.field("part").unwrap_or(&Value::Null);
        match self.last_words(part, place) {
            (Ending::Known, contents) if contents.is_empty() => TextUpdate::default(),
            (_, contents) if text_of(part).is_some() => self.update(place, contents),
            // Only a text has a place for the reader.
            (_, contents) => TextUpdate {
                place: None,
                ..self.update(place, contents)
            },
        }
    }

    /// A message ends. Some services send its texts only here.
    pub(super) fn message_ended(&mut self, event: &Value, item: &Value) -> TextUpdate {
        let mut is_new = self.learn_phase(Place::of_item(event, item, None), item);
        let mut contents = Vec::new();
        let mut last = None;
        for (index, part) in (0..).zip(item.list("content")) {
            let place = Place::of_item(event, item, Some(index));
            let (ending, words) = self.last_words(part, place);
            if ending != Ending::Known || !words.is_empty() {
                is_new = true;
                last = text_of(part).map(|_| place).or(last);
            }
            contents.extend(words);
        }
        if !is_new {
            return TextUpdate::default();
        }
        // The event has one place. With more than one new text, it is the last one.
        let place = last.unwrap_or_else(|| Place::of_item(event, item, None));
        self.update(place, contents)
    }

    /// A citation of a text.
    pub(super) fn citation(&mut self, event: &Value) -> TextUpdate {
        let place = Place::of(event);
        let number = event.number("annotation_index").unwrap_or_default();
        let notes = event.field("annotation").map(std::slice::from_ref);
        match self.new_citations(notes.unwrap_or_default(), place, number) {
            Some(notes) => self.update(place, vec![citations(notes, place)]),
            None => TextUpdate::default(),
        }
    }

    /// The end of a part, and all that nobody has seen of it.
    fn last_words(&mut self, part: &Value, place: Place<'_>) -> (Ending, Vec<Content>) {
        let Some((text, is_refusal)) = text_of(part) else {
            return self.unknown(part, place);
        };
        // An empty copy takes no text away that is out already.
        let text = text.filter(|text| !text.is_empty());
        let ending = self.end(place, text);
        let logprobs = part.field("logprobs").filter(|_| !is_refusal);
        let mut content = rest(ending, text.map(str::to_owned), place, logprobs);
        if let Some(notes) = self.new_citations(part.list("annotations"), place, 0) {
            let content = content.get_or_insert_with(|| citations(Vec::new(), place));
            content.annotations = Some(notes);
        }
        let content = content.map(|content| marked(content, is_refusal));
        (ending, content.into_iter().collect())
    }

    /// A part that nobody knows comes one time, when it is complete.
    fn unknown(&mut self, part: &Value, place: Place<'_>) -> (Ending, Vec<Content>) {
        // The text of a reasoning comes in events of its own.
        if matches!(part.kind(), "" | "reasoning_text" | "summary_text") {
            return (Ending::Known, Vec::new());
        }
        match self.end(place, None) {
            Ending::Known => (Ending::Known, Vec::new()),
            ending => (ending, vec![unknown_part(part)]),
        }
    }

    /// Keeps the letters until the end of the text.
    fn add(&mut self, place: Place<'_>, text: &str, logprobs: Option<&Value>) {
        self.reopen(place);
        let part = self.part(place);
        part.seen.push_str(text);
        part.has_logprobs |= logprobs.is_some_and(is_said);
    }

    /// Letters after the end belong to another text. Services that send no ids use one place for all texts.
    fn reopen(&mut self, place: Place<'_>) {
        let part = self.part(place);
        if part.is_done {
            *part = Part::default();
        }
    }

    /// Ends a text. `whole` is all of it, when the event has it.
    fn end(&mut self, place: Place<'_>, whole: Option<&str>) -> Ending {
        let part = self.part(place);
        if part.is_done {
            return Ending::Known;
        }
        part.is_done = true;
        let seen = std::mem::take(&mut part.seen);
        match whole {
            // Without an id, a replacement would take the text before this one away.
            Some(whole) if whole != seen && seen.is_empty() && !place.is_known() => {
                Ending::Other(MergeMode::Append)
            }
            Some(whole) if whole != seen => Ending::Other(MergeMode::Replace),
            _ => Ending::Same(part.has_logprobs),
        }
    }

    fn part(&mut self, place: Place<'_>) -> &mut Part {
        let message = self.messages.entry(place.key().into_owned());
        let index = place.index.unwrap_or_default();
        message.or_default().parts.entry(index).or_default()
    }

    /// Keeps what the texts of a message are for. `true`: nobody knew it.
    fn learn_phase(&mut self, message: Place<'_>, item: &Value) -> bool {
        let Some(phase) = item.name("phase").map(Phase::from) else {
            return false;
        };
        let known = self.messages.entry(message.key().into_owned());
        let known = &mut known.or_default().phase;
        let is_new = known.as_ref() != Some(&phase);
        *known = Some(phase);
        is_new
    }

    /// Says where these contents belong.
    fn update(&self, place: Place<'_>, contents: Vec<Content>) -> TextUpdate {
        let known = self.messages.get(place.key().as_ref());
        let part = place.index.and_then(|index| known?.parts.get(&index));
        let is_done = part.is_some_and(|part| part.is_done);
        TextUpdate {
            contents,
            message_id: place.item_id.filter(|id| !id.is_empty()).map(str::to_owned),
            phase: known.and_then(|known| known.phase.clone()),
            place: place.for_reader(is_done),
        }
    }

    /// The citations that no event brought before. The service can send each one three times.
    ///
    /// The place decides and not the source, because a text can cite one source two times.
    fn new_citations(
        &mut self,
        notes: &[Value],
        place: Place<'_>,
        first: i64,
    ) -> Option<Vec<Annotation>> {
        let id = place.item_id.filter(|id| !id.is_empty());
        let mut found = Vec::new();
        for (number, note) in (first..).zip(notes) {
            // A service can leave the id of the message out. Then the source must be the same too, so that no citation is lost.
            let id = id.map(str::to_owned);
            let id = id.or_else(|| Some(format!("{} {note}", place.output?)));
            let key = id.zip(place.index).map(|(id, index)| (id, index, number));
            if key.as_ref().is_some_and(|key| self.cited.contains(key)) {
                continue;
            }
            if let Some(note) = annotation(note, Some(number)) {
                found.push(note);
                self.cited.extend(key);
            }
        }
        (!found.is_empty()).then_some(found)
    }
}

/// The text of a part, and whether it is a refusal. Nothing for a part of another type.
fn text_of(part: &Value) -> Option<(Option<&str>, bool)> {
    match part.kind() {
        "output_text" => Some((part.text("text"), false)),
        "refusal" => Some((part.text("refusal"), true)),
        _ => None,
    }
}

/// The content for the end of a text, when the reader does not have all of it.
fn rest(
    ending: Ending,
    text: Option<String>,
    place: Place<'_>,
    logprobs: Option<&Value>,
) -> Option<Content> {
    match ending {
        Ending::Other(mode) => Some(text_part(text.unwrap_or_default(), mode, place, logprobs)),
        Ending::Same(false) if logprobs.is_some_and(is_said) => {
            Some(text_part(String::new(), MergeMode::Append, place, logprobs))
        }
        Ending::Same(_) | Ending::Known => None,
    }
}

fn marked(content: Content, is_refusal: bool) -> Content {
    if is_refusal {
        refusal(content)
    } else {
        content
    }
}
