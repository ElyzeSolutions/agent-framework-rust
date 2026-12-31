//! The list of output items that grows with each content.

use std::collections::HashSet;

use agent_framework_core::types::{
    AgentResponseUpdate, Content, ContentKind, Error, ErrorKind, Result, Role,
};
use serde_json::{Value, json};

use super::MediaRule;
use super::calls::{OpenCall, OpenReasoning};
use super::hosted::OpenWork;
use super::message::OpenMessage;
use super::parts::{content_text, media_part};
#[cfg(feature = "workflows")]
use super::steps::Steps;
use crate::contents::error_text;
use crate::responses::event::Events;

/// The type of the item for a step of a workflow.
pub(super) const STEP: &str = "executor_action";

/// The output items of one answer.
///
/// An item begins with its first content and ends when something else begins, so a reader sees each item as soon as possible. Only
/// work of the provider and calls whose arguments are not complete stay open: their other parts can come later in the message.
pub(in crate::responses) struct Writer {
    pub(in crate::responses) events: Events,
    pub(in crate::responses) media: MediaRule,
    /// Writes also the fields that have nothing to say.
    pub(in crate::responses) full: bool,
    /// Each content is complete. In a stream it can be a piece.
    pub(super) whole: bool,
    /// The status of the items that end now.
    pub(super) closing: String,
    items: Vec<Value>,
    pub(super) message: Option<OpenMessage>,
    pub(super) reasoning: Option<OpenReasoning>,
    pub(super) calls: Vec<OpenCall>,
    pub(super) works: Vec<OpenWork>,
    message_id: Option<String>,
    role: Option<Role>,
    author: Option<String>,
    pub(super) used_ids: HashSet<String>,
    #[cfg(feature = "workflows")]
    pub(in crate::responses) steps: Steps,
    /// What the caller may know about a failure of the run.
    pub(in crate::responses) reason: Option<String>,
}

impl Writer {
    pub(in crate::responses) fn new(media: MediaRule) -> Self {
        Self {
            events: Events::default(),
            media,
            full: false,
            whole: false,
            closing: "completed".to_owned(),
            items: Vec::new(),
            message: None,
            reasoning: None,
            calls: Vec::new(),
            works: Vec::new(),
            message_id: None,
            role: None,
            author: None,
            used_ids: HashSet::new(),
            #[cfg(feature = "workflows")]
            steps: Steps::default(),
            reason: None,
        }
    }

    /// Whether nothing of the answer itself is here. The steps of a workflow do not count.
    pub(in crate::responses) fn is_empty(&self) -> bool {
        let is_step = |item: &Value| item.get("type").is_some_and(|kind| kind == STEP);
        self.items.iter().all(is_step)
    }

    pub(in crate::responses) fn items(&self) -> &[Value] {
        &self.items
    }

    /// Adds the messages of a complete answer.
    pub(in crate::responses) fn add_whole<'a>(
        &mut self,
        messages: impl IntoIterator<Item = (Option<&'a str>, &'a Role, &'a [Content])>,
        status: &str,
    ) -> Result<()> {
        self.whole = true;
        status.clone_into(&mut self.closing);
        for (id, role, contents) in messages {
            self.close_all();
            self.message_id = id.map(str::to_owned);
            self.role = Some(role.clone());
            for content in contents {
                self.add(content)?;
            }
        }
        self.close_all();
        Ok(())
    }

    /// Adds the contents of one piece of a stream. Another id of the message, another role or another author begins a new message.
    pub(in crate::responses) fn add_piece(&mut self, update: &AgentResponseUpdate) -> Result<()> {
        #[cfg(feature = "workflows")]
        if self.step(update)? {
            return Ok(());
        }
        let filled = |text: &'_ Option<String>| text.clone().filter(|text| !text.is_empty());
        let (id, author) = (filled(&update.message_id), filled(&update.author_name));
        let differs = |old: Option<&str>, new: Option<&str>| matches!((old, new), (Some(old), Some(new)) if old != new);
        let role = update.role.as_ref();
        if differs(self.message_id.as_deref(), id.as_deref())
            || differs(self.role.as_ref().map(Role::as_str), role.map(Role::as_str))
            || differs(self.author.as_deref(), author.as_deref())
        {
            self.close_all();
        }
        if id.is_some() {
            self.message_id = id;
        }
        if author.is_some() {
            self.author = author;
        }
        if let Some(role) = role {
            self.role = Some(role.clone());
        }
        let mut contents = update.contents.iter();
        contents.try_for_each(|content| self.add(content))
    }

    /// Ends the items that are still open.
    pub(in crate::responses) fn end(&mut self, status: &str) {
        status.clone_into(&mut self.closing);
        self.close_all();
        #[cfg(feature = "workflows")]
        self.close_steps();
    }

    fn close_all(&mut self) {
        self.close_reasoning();
        self.close_calls(|_| true);
        self.close_works(|_| true);
        self.close_message();
    }

    /// Ends what cannot go on after a content of another kind.
    pub(super) fn make_room(&mut self) {
        self.close_reasoning();
        self.close_message();
        let whole = self.whole;
        self.close_calls(|call| whole || call.looks_complete());
        self.close_works(OpenWork::has_ended);
    }

    fn add(&mut self, content: &Content) -> Result<()> {
        match &content.kind {
            ContentKind::Text(text) => self.text(content, &text.text)?,
            ContentKind::Reasoning(reasoning) => self.think(content, reasoning),
            ContentKind::FunctionCall(call) => self.call(content, call),
            ContentKind::FunctionResult(result) => self.result(content, result),
            ContentKind::Usage(_) => {}
            ContentKind::Error(_) => {
                self.own_part(&error_text(content).unwrap_or_default())?;
            }
            ContentKind::Data(_) | ContentKind::Uri(_) | ContentKind::HostedFile(_) => {
                let part = media_part(content).filter(|_| self.media == MediaRule::Show);
                let part = part.ok_or_else(|| {
                    let kind = content.kind.type_name();
                    let text = format!("Responses output has no standard representation for standalone '{kind}' content");
                    Error::new(ErrorKind::AgentInvalidResponse, text)
                })?;
                self.media(part)?;
            }
            ContentKind::ApprovalRequest(request) => self.ask(content, request),
            ContentKind::ApprovalResponse(response) => self.decision(response),
            ContentKind::ShellCall(call) => self.shell_call(content, call),
            ContentKind::ShellResult(result) => self.shell_result(content, result),
            _ => {
                if !self.work(content) {
                    // The API has no form for it. The client gets it as a message of its own, as Python does.
                    self.make_room();
                    self.own_part(&content_text(content))?;
                    self.close_message();
                }
            }
        }
        Ok(())
    }

    /// The id for the next message: the one of the provider when no message has it yet.
    pub(super) fn next_message_id(&mut self) -> Result<String> {
        if let Some(role) = self.role.as_ref().filter(|role| **role != Role::ASSISTANT) {
            let text = format!(
                "Responses output messages require the `assistant` role; received '{role}'"
            );
            return Err(Error::new(ErrorKind::AgentInvalidResponse, text));
        }
        let given = self.message_id.clone();
        let id = given
            .filter(|id| !self.used_ids.contains(id))
            .unwrap_or_else(|| agent_framework_hosting::new_id("msg"));
        self.used_ids.insert(id.clone());
        Ok(id)
    }

    /// Begins an item and gives its place.
    pub(super) fn begin(&mut self, item: Value) -> usize {
        let index = self.items.len();
        self.events.push("response.output_item.added", || {
            [("output_index", json!(index)), ("item", item.clone())]
        });
        self.items.push(item);
        index
    }

    /// Writes the last form of an item.
    pub(super) fn finish(&mut self, index: usize, item: Value) {
        self.events.push("response.output_item.done", || {
            [("output_index", json!(index)), ("item", item.clone())]
        });
        if let Some(place) = self.items.get_mut(index) {
            *place = item;
        }
    }

    /// Adds an item that is complete.
    pub(super) fn put(&mut self, item: Value) {
        self.make_room();
        let index = self.begin(item.clone());
        self.finish(index, item);
    }
}
