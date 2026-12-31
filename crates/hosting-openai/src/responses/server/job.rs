//! One run: from the session to the last event.

use std::sync::Arc;

use agent_framework_agent::SessionKey;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{
    Agent, AgentStream, ChatOptions, RunRequest, Session, StopToken, Values,
};
use agent_framework_hosting::{AgentState, OpenSession, Outlet, Owner, new_id};
use futures_util::StreamExt as _;
use serde_json::Value;

use super::approvals::remember;
use super::kept::Record;
use crate::conversations::ConversationStore;
use crate::items::{id_of, messages_of};
use crate::page::Page;
use crate::responses::stream::Ending;
use crate::responses::{ResponseEvent, ResponseEvents};

/// The last item of the conversation that the agent knows. The line in front hides the key from an inner agent.
const KNOWN: &str = "_hosting_openai.known_item";

/// Which session the run needs.
#[derive(Debug, Clone)]
pub(super) enum Place {
    /// A new one.
    New,
    /// A copy of the one after this older answer.
    After(SessionKey),
    /// The one of the conversation. Other runs in it wait.
    Conversation,
}

/// Where the events go.
pub(super) enum Reader {
    /// To the caller, who waits for them. A caller who is slow stops the run for this time.
    Caller(Outlet<ResponseEvent>),
    /// Into the record. Nobody waits.
    Record(Arc<Record>),
}

impl Reader {
    pub(super) async fn tell(&self, events: Vec<ResponseEvent>) {
        match self {
            Self::Caller(out) => {
                for event in events {
                    out.send(event).await;
                }
            }
            Self::Record(record) => record.note(events),
        }
    }
}

/// The conversation that gets the items of the run.
pub(super) struct Talk {
    pub(super) store: Arc<dyn ConversationStore>,
    pub(super) owner: Owner,
    pub(super) id: String,
}

pub(super) struct Job {
    pub(super) agent: AgentState,
    pub(super) place: Place,
    /// Where the session is after the run.
    pub(super) key: SessionKey,
    pub(super) keeps: bool,
    pub(super) messages: Vec<Message>,
    pub(super) options: ChatOptions,
    /// What the server says to the agent.
    pub(super) values: Values,
    pub(super) input: Vec<Value>,
    pub(super) talk: Option<Talk>,
    pub(super) stop: StopToken,
}

impl Job {
    /// Opens the session. `None`: the older answer is not here.
    pub(super) async fn open(&self) -> Result<Option<OpenSession>> {
        let mut session = match &self.place {
            Place::New | Place::Conversation => Some(self.agent.open(&self.key, &self.stop).await?),
            Place::After(older) => self.agent.open_branch(older, &self.key, &self.stop).await?,
        };
        if let Some(session) = session.as_mut().filter(|_| !self.keeps) {
            session.forget();
        }
        Ok(session)
    }

    /// Runs the agent and tells all events but the last ones. The session and the conversation are saved when this ends, so a caller
    /// who sees the end of the answer can go on after it at once.
    pub(super) async fn run(
        self,
        session: &OpenSession,
        events: &mut ResponseEvents,
        reader: &Reader,
    ) -> Result<Ending> {
        let mut messages = self.news(session.session()).await?;
        messages.extend(self.messages);
        let request = RunRequest {
            options: self.options,
            values: self.values,
            ..RunRequest::new(messages)
        };
        let agent = self.agent.agent().await?;
        let (talk, input) = (self.talk.as_ref(), self.input);
        let from = self.key.session_id();
        let read = async |run: AgentStream| {
            let ending = follow(run, session.session(), from, events, reader).await?;
            if let Some(talk) = talk {
                write(talk, session.session(), input, &ending).await?;
            }
            Ok(ending)
        };
        let end = session.run(&*agent as &dyn Agent, request, &self.stop, read);
        let end = end.await;
        if let Some(talk) = talk
            && let Ok(None) = talk.store.get(&talk.owner, &talk.id).await
        {
            // The run saved its session after somebody deleted the conversation, and nobody could delete the session any more.
            self.agent.session_store().delete(&self.key).await?;
        }
        end
    }

    /// The items that came into the conversation without this agent, as messages.
    async fn news(&self, session: &Session) -> Result<Vec<Message>> {
        let Some(talk) = &self.talk else {
            return Ok(Vec::new());
        };
        let known: Option<String> = session.get(KNOWN)?;
        if let Some(known) = &known
            && talk
                .store
                .item(&talk.owner, &talk.id, known)
                .await?
                .is_none()
        {
            // Somebody deleted the item, so nobody can say what is new. The session has the messages of all runs.
            return Ok(Vec::new());
        }
        let mut page = Page::oldest_first(known);
        let mut items = Vec::new();
        while let Some(part) = talk.store.items(&talk.owner, &talk.id, &page).await? {
            page.after = part.items.last().map(|item| id_of(item).to_owned());
            items.extend(part.items);
            if !part.has_more {
                break;
            }
        }
        Ok(messages_of(&items))
    }
}

async fn follow(
    mut run: AgentStream,
    session: &Session,
    from: &str,
    events: &mut ResponseEvents,
    reader: &Reader,
) -> Result<Ending> {
    while let Some(update) = run.next().await {
        let update = update?;
        remember(session, from, &update.contents)?;
        reader.tell(events.update(&update)?).await;
    }
    let answer = run.finish().await?;
    for message in &answer.messages {
        remember(session, from, &message.contents)?;
    }
    events.conclude(&answer)
}

/// Adds the input and the output of a run to its conversation.
async fn write(talk: &Talk, session: &Session, input: Vec<Value>, ending: &Ending) -> Result<()> {
    let (_, answer) = ending;
    let mut items = input;
    if let Some(Value::Array(output)) = answer.get("output") {
        items.extend(output.iter().cloned());
    }
    // Not each provider gives a new id to each message.
    for item in &mut items {
        let id = id_of(item);
        if talk.store.item(&talk.owner, &talk.id, id).await?.is_some() {
            let prefix = id.split_once('_').map_or("item", |(prefix, _)| prefix);
            let id = Value::from(new_id(prefix));
            if let Some(fields) = item.as_object_mut() {
                fields.insert("id".to_owned(), id);
            }
        }
    }
    let last = items.last().map(|item| id_of(item).to_owned());
    if !talk.store.add(&talk.owner, &talk.id, items).await? {
        let text = "The conversation was deleted while the agent worked.";
        return Err(Error::new(ErrorKind::Storage, text));
    }
    if let Some(last) = last {
        session.set(KNOWN, last);
    }
    Ok(())
}
