//! What a writer remembers about the run.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use crate::ids::new_id;

/// The text message that is open.
#[derive(Debug, Default)]
pub(super) struct OpenText {
    pub(super) id: String,
    pub(super) text: String,
    /// The number of letters in `text`. Positions of annotations count letters, not bytes.
    pub(super) letters: u64,
    /// How many pieces came.
    pub(super) pieces: usize,
}

impl OpenText {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }
}

/// One call of a tool.
#[derive(Debug)]
pub(super) struct Call {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) arguments: String,
    pub(super) has_ended: bool,
}

impl Call {
    pub(super) fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "type": "function",
            "function": {"name": self.name, "arguments": self.arguments},
        })
    }
}

/// All calls of the run. An id can come again after its call has ended: then it is another call.
#[derive(Debug, Default)]
pub(super) struct Calls {
    all: Vec<Call>,
    latest: HashMap<String, usize>,
    /// The call that pieces without an id belong to.
    current: Option<String>,
}

impl Calls {
    pub(super) fn all(&self) -> &[Call] {
        &self.all
    }

    pub(super) fn add(&mut self, id: &str, name: &str, arguments: &str) -> usize {
        let position = self.all.len();
        self.all.push(Call {
            id: id.to_owned(),
            name: name.to_owned(),
            arguments: arguments.to_owned(),
            has_ended: false,
        });
        self.latest.insert(id.to_owned(), position);
        position
    }

    pub(super) fn position(&self, id: &str) -> Option<usize> {
        self.latest.get(id).copied()
    }

    pub(super) fn latest(&self, id: &str) -> Option<&Call> {
        self.all.get(self.position(id)?)
    }

    pub(super) fn latest_mut(&mut self, id: &str) -> Option<&mut Call> {
        let position = self.position(id)?;
        self.all.get_mut(position)
    }

    pub(super) fn is_open(&self, id: &str) -> bool {
        self.latest(id).is_some_and(|call| !call.has_ended)
    }

    /// Marks the call as ended. True when it was open.
    pub(super) fn end(&mut self, id: &str) -> bool {
        self.latest_mut(id)
            .is_some_and(|call| !std::mem::replace(&mut call.has_ended, true))
    }

    pub(super) fn open(&self) -> impl Iterator<Item = &Call> {
        self.all.iter().filter(|call| !call.has_ended)
    }

    pub(super) fn current_id(&self) -> Option<&str> {
        self.current.as_deref()
    }

    pub(super) fn set_current(&mut self, id: Option<&str>) {
        self.current = id.map(str::to_owned);
    }
}

/// The message of a tool result, and the call that it answers.
#[derive(Debug)]
pub(super) struct ToolMessage {
    pub(super) message: JsonMap,
    /// The position of the call. Nothing when this run did not make it.
    pub(super) call: Option<usize>,
}

/// The order in which the model gave its texts, calls and reasoning.
#[derive(Debug, Default)]
pub(super) struct Segments {
    all: Vec<Segment>,
    /// The ids of messages that are used.
    ids: HashSet<String>,
    texts: Vec<TextSegment>,
    text_ids: HashMap<String, usize>,
}

/// One message of the snapshot.
#[derive(Debug)]
pub(super) enum Segment {
    /// The position of the text.
    Text(usize),
    /// The positions of the calls.
    Calls { id: String, calls: Vec<usize> },
    /// The id of the reasoning.
    Reasoning(String),
    /// A result came. A later call starts a new message.
    Results,
}

#[derive(Debug)]
pub(super) struct TextSegment {
    pub(super) id: String,
    pub(super) text: String,
    pub(super) annotations: Vec<Value>,
}

impl Segments {
    pub(super) fn all(&self) -> &[Segment] {
        &self.all
    }

    /// The position of the text of this message. A new message gets a place at the end.
    pub(super) fn text(&mut self, id: &str) -> usize {
        if let Some(position) = self.text_ids.get(id) {
            return *position;
        }
        let position = self.texts.len();
        self.ids.insert(id.to_owned());
        self.text_ids.insert(id.to_owned(), position);
        self.all.push(Segment::Text(position));
        self.texts.push(TextSegment {
            id: id.to_owned(),
            text: String::new(),
            annotations: Vec::new(),
        });
        position
    }

    pub(super) fn has_text(&self) -> bool {
        self.texts.iter().any(|text| !text.text.is_empty())
    }

    pub(super) fn text_at(&self, position: usize) -> Option<&TextSegment> {
        self.texts.get(position)
    }

    pub(super) fn text_at_mut(&mut self, position: usize) -> Option<&mut TextSegment> {
        self.texts.get_mut(position)
    }

    /// Adds a call and gives the id of its message. An open message without a text gives its id to the first calls.
    pub(super) fn add_call(&mut self, call: usize, open_message: Option<&str>) -> String {
        if let Some(Segment::Calls { id, calls }) = self.all.last_mut() {
            calls.push(call);
            return id.clone();
        }
        let id = match open_message {
            Some(id) if !self.ids.contains(id) => id.to_owned(),
            _ => new_id(),
        };
        self.ids.insert(id.clone());
        self.all.push(Segment::Calls {
            id: id.clone(),
            calls: vec![call],
        });
        id
    }

    /// Do calls have this id?
    pub(super) fn is_of_calls(&self, id: &str) -> bool {
        self.ids.contains(id) && !self.text_ids.contains_key(id)
    }

    pub(super) fn add_reasoning(&mut self, id: &str) {
        self.ids.insert(id.to_owned());
        self.all.push(Segment::Reasoning(id.to_owned()));
    }

    pub(super) fn add_results(&mut self) {
        self.all.push(Segment::Results);
    }
}

/// The reasoning of the run by id.
#[derive(Debug, Default)]
pub(super) struct Reasoning {
    pub(super) open: Option<String>,
    all: Vec<Thought>,
    positions: HashMap<String, usize>,
}

#[derive(Debug)]
struct Thought {
    id: String,
    text: String,
    protected: Option<String>,
}

impl Reasoning {
    /// Adds a piece. True when this is the first one with this id.
    pub(super) fn add(&mut self, id: &str, text: &str, protected: Option<&str>) -> bool {
        let known = self
            .positions
            .get(id)
            .and_then(|position| self.all.get_mut(*position));
        let is_new = known.is_none();
        if let Some(thought) = known {
            thought.text.push_str(text);
            if let Some(protected) = protected {
                thought.protected = Some(protected.to_owned());
            }
        } else {
            self.positions.insert(id.to_owned(), self.all.len());
            self.all.push(Thought {
                id: id.to_owned(),
                text: text.to_owned(),
                protected: protected.map(str::to_owned),
            });
        }
        is_new
    }

    pub(super) fn messages(&self) -> impl Iterator<Item = JsonMap> {
        self.all.iter().map(Thought::to_message)
    }

    pub(super) fn message(&self, id: &str) -> Option<JsonMap> {
        self.all
            .get(*self.positions.get(id)?)
            .map(Thought::to_message)
    }
}

impl Thought {
    fn to_message(&self) -> JsonMap {
        let mut message = JsonMap::from_iter([
            ("id".to_owned(), Value::from(self.id.as_str())),
            ("role".to_owned(), "reasoning".into()),
            ("content".to_owned(), self.text.as_str().into()),
        ]);
        if let Some(protected) = &self.protected {
            message.insert("encryptedValue".to_owned(), protected.as_str().into());
        }
        message
    }
}
