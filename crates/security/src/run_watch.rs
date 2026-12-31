//! Follows the messages of one run: the ones that it starts with, the ones that come later, and the replies of the model.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::transcript::{Entry, MessageKey, MessageList, Origin};
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, ContentKind, Error, ErrorKind, Message, Result, Role,
};
use agent_framework_core::{
    BoxFuture, ChatContext, Middleware, MiddlewareFuture, Next, Session, StreamWatch, Turn, keys,
};
use agent_framework_engine::STOPPED_ANSWER;
use serde_json::Value;

use crate::memory::{News, all_hashes, hashes, of_conversation, of_token};
use crate::provider::Labeler;
use crate::replay::Reader;
use crate::{Confidentiality, Integrity, Label, Scope};

const NO_ORIGIN: &str =
    "Cannot label a compacted message without verified context provider inputs.";

/// The name for the source of the messages that come while a run works.
pub(crate) const LATE_MESSAGES: &str = "late_messages";

/// Knows which labels the messages of the providers have.
pub(crate) struct Sources {
    labeler: Option<Labeler>,
    /// The messages that the program was asked about in this run, with their source. The input of the run has none.
    asked: HashSet<(Option<String>, Vec<String>)>,
}

impl Sources {
    pub(crate) fn new(labeler: Option<Labeler>) -> Self {
        Self {
            labeler,
            asked: HashSet::new(),
        }
    }

    /// A history can save the input of the run, and give it to the next call.
    fn add_input(&mut self, message: &Message) -> Result<()> {
        if self.labeler.is_some() {
            self.asked.insert((None, all_hashes(message)?));
        }
        Ok(())
    }

    /// Asks the program about a message, one time in a run. `None`: there is nobody to ask.
    fn ask(&mut self, source: &str, message: &Message) -> Result<Option<Label>> {
        let Some(labeler) = &self.labeler else {
            return Ok(None);
        };
        let name = all_hashes(message)?;
        let is_input = self.asked.contains(&(None, name.clone()));
        let is_new = self.asked.insert((Some(source.to_owned()), name));
        Ok(Some(if is_new && !is_input {
            labeler(source, message)
        } else {
            // This answer is in the label already.
            Label::default()
        }))
    }
}

/// Reads the messages of a run in the order of the list.
struct Round<'a> {
    reader: Reader<'a>,
    sources: &'a mut Sources,
    /// The notebook of the run. The loop has none any more.
    turn: Option<&'a Turn>,
    /// The messages that count as the ones of a stranger. They are read together: a question and its call can be in two of them.
    strangers: Vec<&'a Message>,
}

impl<'a> Round<'a> {
    fn read(&mut self, entry: &'a Entry, is_restored: bool) -> Result<()> {
        let message = &*entry.message;
        // What a middleware of the program adds is gone after the call. It is trusted, unless it says something else about itself.
        match &entry.origin {
            Origin::ThisCall => self.reader.claimed(message),
            // A middleware made a list of its own.
            Origin::Input if self.turn.is_none() && entry.key().is_none() => {
                self.reader.claimed(message)
            }
            Origin::Run => own(&mut self.reader, message),
            // The loop has it already, so the start of the run read it.
            Origin::Input if self.turn.is_none() => self.reader.cover([message]),
            Origin::History(id) if **id == *keys::SETTLEMENT && is_restored => {
                left(&mut self.reader, message)
            }
            Origin::Late => self.late(message),
            Origin::History(id) => self.provided(id, message, true),
            Origin::Context(id) => self.provided(id, message, false),
            // The input, and each origin that this crate does not know, is the text of a stranger.
            _ => {
                self.strangers.push(message);
                self.sources.add_input(message)
            }
        }
    }

    fn provided(&mut self, id: &Arc<str>, message: &'a Message, is_history: bool) -> Result<()> {
        let originals = self.turn.and_then(|turn| turn.replaced(id, message));
        if self.sources.labeler.is_some() {
            if self.turn.is_none() && self.reader.is_known(message)? {
                return Ok(());
            }
            return self.asked(id, message, originals);
        }
        match originals {
            None if !is_history => self.reader.provided(message),
            None | Some([]) => {
                self.strangers.push(message);
                Ok(())
            }
            Some(originals) => {
                let originals = originals.iter().map(|(_, message)| &**message);
                self.strangers.extend(originals);
                self.reader.cover([message])
            }
        }
    }

    /// A program can put a text into a run from anywhere, so it counts as a message of a provider.
    fn late(&mut self, message: &Message) -> Result<()> {
        if let Some(labeler) = &self.sources.labeler {
            self.reader
                .news
                .labels
                .push(labeler(LATE_MESSAGES, message));
            // A history can save it, and give it to the next call.
            self.sources.add_input(message)?;
            return self.reader.cover([message]);
        }
        self.reader.provided(message)
    }

    fn asked(
        &mut self,
        id: &str,
        message: &Message,
        originals: Option<&[(Arc<str>, Arc<Message>)]>,
    ) -> Result<()> {
        let labels = &mut self.reader.news.labels;
        match originals {
            None => labels.extend(self.sources.ask(id, message)?),
            Some([]) => return Err(Error::new(ErrorKind::MiddlewareFailure, NO_ORIGIN)),
            Some(originals) => {
                for (id, original) in originals {
                    labels.extend(self.sources.ask(id, original)?);
                }
                self.reader
                    .cover(originals.iter().map(|(_, message)| &**message))?;
            }
        }
        self.reader.cover([message])
    }

    fn end(mut self) -> Result<News> {
        self.reader.strangers(self.strangers)?;
        Ok(self.reader.news)
    }
}

/// Chat middleware for one run.
pub(crate) struct RunWatch {
    scope: Scope,
    session: Session,
    seen: Mutex<Seen>,
}

struct Seen {
    keys: HashSet<MessageKey>,
    sources: Sources,
}

impl RunWatch {
    /// Reads the messages that the run starts with.
    pub(crate) fn start(
        scope: Scope,
        mut sources: Sources,
        turn: &Turn,
        messages: &MessageList,
    ) -> Result<Self> {
        let is_restored = scope.has_label()?;
        let mut round = Round {
            reader: Reader::new(&scope, &turn.session)?,
            sources: &mut sources,
            turn: Some(turn),
            strangers: Vec::new(),
        };
        for entry in messages.entries() {
            round.read(entry, is_restored)?;
        }
        let news = round.end()?;
        scope.learn(news)?;
        let keys = messages.entries().iter().filter_map(Entry::key).collect();
        Ok(Self {
            scope,
            session: turn.session.clone(),
            seen: Mutex::new(Seen { keys, sources }),
        })
    }

    /// Reads the messages that are new since the last call of the model.
    fn look(&self, messages: &MessageList) -> Result<()> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let Seen { keys, sources } = &mut *seen;
        let mut round = Round {
            reader: Reader::new(&self.scope, &self.session)?,
            sources,
            turn: None,
            strangers: Vec::new(),
        };
        let mut new = Vec::new();
        for entry in messages.entries() {
            if entry.key().is_some_and(|key| keys.contains(&key)) {
                continue;
            }
            new.extend(entry.key());
            let replaced = entry.stands_for();
            if !replaced.is_empty() && replaced.iter().all(|key| keys.contains(key)) {
                // A summary of messages that are in the label.
                round.reader.cover([&*entry.message])?;
                continue;
            }
            round.read(entry, true)?;
        }
        let news = round.end()?;
        self.scope.learn_more(news)?;
        keys.extend(new);
        Ok(())
    }
}

impl Middleware<ChatContext> for RunWatch {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            self.look(&context.request.messages)?;
            next.run(context).await?;
            let watch = ReplyWatch {
                scope: self.scope.clone(),
                has_work_of_service: false,
            };
            context.change_reply(|reply| reply.watch(watch));
            Ok(())
        })
    }
}

/// Reads a reply before a tool of it can start.
struct ReplyWatch {
    scope: Scope,
    /// The label has the work of the service in this reply already.
    has_work_of_service: bool,
}

/// The label of work that a service did itself. The defaults for the tools of the program say nothing about it: a stranger wrote the
/// page, and the service put data of the conversation into its search.
fn of_service() -> Label {
    Label::new(Integrity::Untrusted, Confidentiality::Private)
}

/// Reads a message that this conversation made. A reply was read when it came, and the tracker saw each result. So nothing changes,
/// unless somebody else put the message there.
pub(crate) fn own(reader: &mut Reader<'_>, message: &Message) -> Result<()> {
    if reader.is_known(message)? {
        return Ok(());
    }
    if has_work_of_service(message) {
        reader.news.labels.push(of_service());
    }
    reader.claimed(message)?;
    reader.cover([message])
}

/// Reads a message that the last run left when it ended too early. Most of them are messages of this conversation. But a run can end before
/// anybody read its input, and then the message is still the one of a client.
fn left(reader: &mut Reader<'_>, message: &Message) -> Result<()> {
    // Only the framework sets the mark: the start of an answer. Nobody noted it, because the reply had no end.
    let is_half = message.additional_properties.get(STOPPED_ANSWER) == Some(&Value::Bool(true));
    if !is_half {
        let mut unread = message.clone();
        unread.contents.clear();
        for content in &message.contents {
            let is_seen = message.role == Role::TOOL && is_result(content);
            if !is_seen && !is_noted(reader, message, content)? {
                unread.contents.push(content.clone());
            }
        }
        if !unread.contents.is_empty() {
            let label = reader.labels_of(&[&unread])?;
            reader.news.labels.push(label);
        }
    }
    own(reader, message)
}

/// True when the label covers a content, also when the run gave it the name of the agent, an id or the mark of a request since then.
fn is_noted(reader: &Reader<'_>, message: &Message, content: &Content) -> Result<bool> {
    let mut plain = content.clone();
    plain.user_input_request = false;
    if let Some(call) = plain.as_function_call_mut() {
        call.id = None;
    }
    for author in [message.author_name.clone(), None] {
        for content in [content, &plain] {
            let mut one = Message::new(message.role.clone(), vec![content.clone()]);
            one.author_name.clone_from(&author);
            if reader.is_known(&one)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

impl ReplyWatch {
    /// Reads a part before anybody gets it. A reader can stop here, and then the session keeps the part.
    fn see(&mut self, update: &ChatResponseUpdate) -> Result<()> {
        if self.has_work_of_service || !update.contents.iter().any(is_hosted) {
            return Ok(());
        }
        let labels = vec![of_service()];
        self.scope.learn_more(News {
            labels,
            ..News::default()
        })?;
        self.has_work_of_service = true;
        Ok(())
    }

    fn read(&self, response: &ChatResponse) -> Result<()> {
        let mut news = News::default();
        for message in &response.messages {
            news.covered.extend(hashes(message)?);
        }
        let mut contents = response.messages.iter().flat_map(|one| &one.contents);
        if contents.any(is_hosted) {
            news.labels.push(of_service());
        }
        let id = response.conversation_id.as_deref().map(of_conversation);
        let token = response.continuation_token.as_ref().map(of_token);
        news.conversations.extend(id.into_iter().chain(token));
        self.scope.learn_more(news).map(drop)
    }
}

impl StreamWatch<ChatResponseUpdate, ChatResponse> for ReplyWatch {
    fn update(&mut self, update: ChatResponseUpdate) -> BoxFuture<'_, Result<ChatResponseUpdate>> {
        let end = self.see(&update).map(|()| update);
        Box::pin(std::future::ready(end))
    }

    fn end(&mut self, end: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        let end = end.and_then(|response| self.read(&response).map(|()| response));
        Box::pin(std::future::ready(end))
    }
}

/// The result of a tool of this conversation, when the message is one of a tool.
const fn is_result(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::FunctionResult(_)
            | ContentKind::ShellResult(_)
            | ContentKind::ComputerResult(_)
    )
}

/// True when a message has work of the service. The results of the tools of this conversation are messages of a tool.
fn has_work_of_service(message: &Message) -> bool {
    let is_of_tool = message.role == Role::TOOL;
    let mut contents = message.contents.iter();
    contents.any(|content| is_hosted(content) && !(is_of_tool && is_result(content)))
}

/// Work that the service did itself. The model read its result, and nobody here could hide it. A kind that is not known counts too.
fn is_hosted(content: &Content) -> bool {
    // A citation means that the text comes from a page or a file.
    let has_source = content
        .annotations
        .as_ref()
        .is_some_and(|one| !one.is_empty());
    let is_own = match &content.kind {
        ContentKind::FunctionCall(call) => !call.hosted,
        ContentKind::Text(_)
        | ContentKind::Reasoning(_)
        | ContentKind::Data(_)
        | ContentKind::Uri(_)
        | ContentKind::Error(_)
        | ContentKind::Usage(_)
        | ContentKind::HostedFile(_)
        | ContentKind::HostedVectorStore(_)
        | ContentKind::ImageGenerationCall(_)
        | ContentKind::ImageGenerationResult(_)
        | ContentKind::ShellCall(_)
        | ContentKind::ComputerCall(_)
        | ContentKind::ApprovalRequest(_)
        | ContentKind::ConsentRequest(_) => true,
        _ => false,
    };
    has_source || !is_own
}
