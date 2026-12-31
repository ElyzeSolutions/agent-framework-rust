//! Texts and the notes on them.

use agent_framework_core::types::Annotation;
use serde_json::{Value, json};

use super::flow::OpenText;
use super::{EventWriter, custom};
use crate::ids::new_id;
use crate::protocol::{Event, EventKind};

impl EventWriter {
    /// Opens a text message before its first text, so that calls of tools have a message to belong to.
    pub fn open_message(&mut self) -> Event {
        let id = new_id();
        self.text = Some(OpenText::new(id.clone()));
        started(id)
    }

    /// Closes the open text message.
    pub fn close_text(&mut self) -> Option<Event> {
        self.text.take().map(|text| ended(text.id))
    }

    pub(super) fn write_text(
        &mut self,
        text: &str,
        annotations: Option<&[Annotation]>,
        events: &mut Vec<Event>,
    ) {
        let annotations = annotations.unwrap_or_default();
        if self.hides_text || self.is_waiting || (text.is_empty() && annotations.is_empty()) {
            return;
        }
        // Some providers send the whole text again after its pieces. After one piece nobody can say if it is a repeat or a
        // real second piece, so it stays.
        let is_repeat = self
            .text
            .as_ref()
            .is_some_and(|open| open.pieces > 1 && !open.text.is_empty() && open.text == text);
        if is_repeat && annotations.is_empty() {
            return;
        }
        let open = match self.text.take() {
            // The calls took the id of the open message.
            Some(open) if self.segments.is_of_calls(&open.id) => {
                events.push(ended(open.id));
                begin(events)
            }
            Some(open) => open,
            None => begin(events),
        };
        let open = self.text.insert(open);
        let place = self.segments.text(&open.id);
        let Some(segment) = self.segments.text_at_mut(place) else {
            return;
        };
        let offset = open.letters;
        let is_new_text = !text.is_empty() && !is_repeat;
        if is_new_text {
            events.push(
                EventKind::TextMessageContent {
                    message_id: open.id.clone(),
                    delta: text.to_owned(),
                }
                .into(),
            );
            open.text.push_str(text);
            open.letters += letters(text);
            open.pieces += 1;
            segment.text.push_str(text);
        }
        let mut notes: Vec<Value> = annotations.iter().map(note).collect();
        if is_new_text {
            for note in &mut notes {
                move_spans(note, offset);
            }
        }
        if is_repeat {
            // The same note can come two times on purpose. So count them: only what is more than before is new.
            let mut known: Vec<&Value> = segment.annotations.iter().collect();
            notes.retain(|note| {
                let place = known.iter().position(|known| *known == note);
                place.map(|place| known.swap_remove(place)).is_none()
            });
        }
        if !notes.is_empty() {
            segment.annotations.extend(notes.iter().cloned());
            events.push(custom(
                "annotations",
                json!({"messageId": open.id, "annotations": notes}),
            ));
        }
    }
}

fn begin(events: &mut Vec<Event>) -> OpenText {
    let id = new_id();
    events.push(started(id.clone()));
    OpenText::new(id)
}

fn started(message_id: String) -> Event {
    EventKind::TextMessageStart {
        message_id,
        role: "assistant".to_owned(),
        name: None,
    }
    .into()
}

fn ended(message_id: String) -> Event {
    EventKind::TextMessageEnd { message_id }.into()
}

fn letters(text: &str) -> u64 {
    u64::try_from(text.chars().count()).unwrap_or(u64::MAX)
}

/// The note without the object of the provider.
fn note(annotation: &Annotation) -> Value {
    let mut fields = annotation.0.clone();
    fields.remove("raw_representation");
    fields.into()
}

/// Positions in a piece become positions in the whole text. Positions in a source document stay.
fn move_spans(note: &mut Value, offset: u64) {
    if offset == 0
        || note
            .get("annotated_regions_coordinate_space")
            .is_some_and(|space| space != "content")
    {
        return;
    }
    let regions = note.get_mut("annotated_regions");
    for region in regions.and_then(Value::as_array_mut).into_iter().flatten() {
        if region.get("type").is_none_or(|kind| kind != "text_span") {
            continue;
        }
        for name in ["start_index", "end_index"] {
            if let Some(index) = region.get_mut(name)
                && let Some(old) = index.as_u64()
            {
                *index = old.saturating_add(offset).into();
            }
        }
    }
}
