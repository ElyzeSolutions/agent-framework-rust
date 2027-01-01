//! Parts of the inside, for the tests of this repository. They are no part of the interface.

use std::collections::BTreeMap;

use agent_framework_core::Session;
use agent_framework_core::types::{
    AgentResponseUpdate, Annotation, Content, FinishReason, JsonMap, Message, Result, UsageDetails,
};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::OpenApprovals;
use agent_framework_foundry_hosting::waiting_approvals;
use serde_json::Value;

use crate::answer::{Answer, Head};
use crate::clean::clean_map;
use crate::convert::{Questions, history_messages, input_messages};
use crate::failure::Failure;
use crate::host::decisions;
use crate::output::{Meaning, Output, USAGE, cite};
use crate::server::create;

/// Writes contents as items and gives the events.
#[derive(Debug)]
pub struct Tracker(Output);

fn head(id: &str) -> Head {
    Head {
        id: id.to_owned(),
        ..Head::default()
    }
}

impl Tracker {
    /// A tracker for a new answer. Its first two events are gone already.
    #[must_use]
    pub fn new(id: &str) -> Self {
        let mut answer = Answer::new(head(id), true);
        answer.start();
        answer.take_events();
        Self(Output::new(answer, ConsentOrigins::default()).0)
    }

    /// A tracker for the request of a caller. `stored` is what a store has of the answer, after a restart.
    ///
    /// # Errors
    ///
    /// The notes of the host are damaged.
    pub fn of_request(id: &str, mut request: JsonMap, stored: Option<JsonMap>) -> Result<Self> {
        clean_map(&mut request);
        let head = create::head(&id.into(), "session", &request, false);
        let answer = match stored {
            Some(stored) => Answer::restored(head, stored, true),
            None => Answer::new(head, true),
        };
        let (output, notes) = Output::new(answer, ConsentOrigins::default());
        notes.map_err(Failure::into_error)?;
        Ok(Self(output))
    }

    /// The answer for a caller.
    #[must_use]
    pub fn public(&self) -> Value {
        self.0.answer.public()
    }

    /// Goes on with what a store has of an answer.
    ///
    /// # Errors
    ///
    /// The notes of the host are damaged.
    pub fn restored(id: &str, stored: JsonMap) -> Result<Self> {
        let answer = Answer::restored(head(id), stored, true);
        let (output, notes) = Output::new(answer, ConsentOrigins::default());
        notes.map_err(Failure::into_error)?;
        Ok(Self(output))
    }

    /// The answer for a store.
    #[must_use]
    pub fn stored(&self) -> JsonMap {
        self.0.answer.stored()
    }

    /// Goes on as after a restart.
    ///
    /// # Errors
    ///
    /// The notes of the host are damaged.
    pub fn restart(&self) -> Result<Self> {
        Self::restored(self.0.answer.id(), self.stored())
    }

    /// The items until now, as the caller sees them.
    #[must_use]
    pub fn items(&self) -> Vec<Value> {
        self.0.answer.items().public()
    }

    /// The counts in the form of the protocol.
    #[must_use]
    pub fn usage(&self) -> Option<Value> {
        self.0.usage()
    }

    /// Sets the counts that the store has.
    pub fn save_usage(&mut self, counts: &UsageDetails) {
        let counts = serde_json::to_value(counts).unwrap_or_default();
        self.0.answer.notes.insert(USAGE.to_owned(), counts);
    }

    /// The new events.
    pub fn events(&mut self) -> Vec<Value> {
        let events = self.0.answer.take_events().into_iter();
        let data = events.filter_map(|event| {
            let (_, data) = event.split_once("data: ")?;
            serde_json::from_str(data.trim()).ok()
        });
        data.collect()
    }

    /// Writes a content.
    ///
    /// # Errors
    ///
    /// The protocol cannot say it.
    pub fn add(
        &mut self,
        content: &Content,
        message_id: Option<&str>,
        source: Option<&str>,
    ) -> Result<()> {
        let meaning = Meaning {
            source,
            ..Meaning::default()
        };
        let done = self.0.add(content, message_id, meaning);
        done.map_err(Failure::into_error)
    }

    /// Writes a whole message.
    ///
    /// # Errors
    ///
    /// The protocol cannot say it.
    pub fn add_message(&mut self, update: &AgentResponseUpdate) -> Result<()> {
        let meaning = Meaning {
            is_whole: true,
            ..Meaning::default()
        };
        let done = self.0.update(update, meaning);
        done.map_err(Failure::into_error)
    }

    /// Keeps why the model stopped.
    pub fn finish_reason(&mut self, reason: &str) {
        let reason = FinishReason::from(reason.to_owned());
        self.0.finish_reason(Some(&reason));
    }

    /// Why the answer is not complete.
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        self.0.reason()
    }

    /// True when a person must give a consent first.
    #[must_use]
    pub fn asks_consent(&self) -> bool {
        self.0.asks_consent()
    }

    /// Ends the open item.
    pub fn close(&mut self, is_last: bool) {
        self.0.close(is_last);
    }

    /// Ends the open item and the searches without a result.
    pub fn close_all(&mut self) {
        self.0.close_all(false);
    }

    /// Forgets the sources that no text used.
    pub fn drop_sources(&mut self) {
        self.0.drop_sources();
    }

    /// The tokens of a source start again at zero.
    pub fn close_source(&mut self, source: Option<&str>) {
        self.0.counts().close_source(source);
    }
}

/// The annotations of a text in the form of the protocol.
#[must_use]
pub fn annotations(notes: &[Annotation]) -> Vec<Value> {
    cite::annotations(Some(notes))
}

/// The container, the id and the name of each file that a result names.
#[must_use]
pub fn container_files(result: &Content) -> Vec<(String, String, String)> {
    let files = cite::container_files(result).into_iter();
    files
        .map(|file| (file.container_id, file.file_id, file.filename))
        .collect()
}

/// The messages for items that a caller sent.
///
/// # Errors
///
/// An item has a wrong form.
pub fn messages_of_input(items: &[JsonMap]) -> Result<Vec<Message>> {
    input_messages(items, &Questions::default(), false).map_err(Failure::into_error)
}

/// The same for a caller that answers questions of this session. `ids` has the id of the agent for each id of the caller.
///
/// # Errors
///
/// An item has a wrong form, or its question is not open.
pub fn messages_with_questions(
    items: &[JsonMap],
    session: &Session,
    ids: &BTreeMap<String, String>,
) -> Result<Vec<Message>> {
    let questions = Questions {
        open: waiting_approvals(session)?,
        ids: ids.clone(),
        answered: ids.clone(),
        ..Questions::default()
    };
    input_messages(items, &questions, true).map_err(Failure::into_error)
}

/// Who answered questions of an agent, and in which turn.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Decided<'a> {
    /// The answer of the turn.
    pub response_id: &'a str,
    /// The person.
    pub user: Option<&'a str>,
}

impl<'a> Decided<'a> {
    /// Who answered in this turn.
    #[must_use]
    pub fn new(response_id: &'a str, user: Option<&'a str>) -> Self {
        Self { response_id, user }
    }
}

impl Decided<'_> {
    /// Keeps the decisions until the run used them. `ids` has pairs of an id of the caller and an id of the agent.
    ///
    /// # Errors
    ///
    /// The session is damaged.
    pub fn stage(&self, session: &Session, ids: &[(&str, &str)], approve: bool) -> Result<()> {
        let answer = |(id, _): &(&str, &str)| {
            JsonMap::from_iter([
                ("approval_request_id".to_owned(), Value::from(*id)),
                ("approve".to_owned(), Value::from(approve)),
            ])
        };
        let answers: Vec<JsonMap> = ids.iter().map(answer).collect();
        let ids = ids.iter();
        let ids = ids.map(|(id, native)| ((*id).to_owned(), (*native).to_owned()));
        let open = OpenApprovals::of(session)?;
        let (id, user) = (self.response_id, self.user);
        let records = decisions::candidates(&open, answers.iter(), &ids.collect(), id, user);
        decisions::stage(session, &records, id).map_err(Failure::into_error)
    }

    /// Moves the used decisions into the log, as the end of a turn does it.
    ///
    /// # Errors
    ///
    /// The session is damaged.
    pub fn record(&self, session: &Session) -> Result<()> {
        decisions::record(session, self.response_id, true).map_err(Failure::into_error)
    }
}

/// The messages for items that a store has.
///
/// # Errors
///
/// An item has a wrong form.
pub fn messages_of_history(items: &[JsonMap]) -> Result<Vec<Message>> {
    let answered = BTreeMap::new();
    history_messages(items, &answered).map_err(Failure::into_error)
}

/// A new id for an item of this answer.
#[must_use]
pub fn new_id(prefix: &str, near: &str) -> String {
    crate::ids::new_id(prefix, near)
}

/// True for an id that the service takes.
#[must_use]
pub fn is_valid_id(id: &str) -> bool {
    crate::ids::is_valid(id)
}

/// The fields of a body that a host without a parser does not read.
#[must_use]
pub fn extra_fields(body: &JsonMap) -> Vec<String> {
    crate::request::extra_fields(body)
        .map(str::to_owned)
        .collect()
}
