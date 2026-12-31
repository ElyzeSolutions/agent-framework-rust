//! Where an update comes from, and which chats the agent answers.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_hosting::Owner;
use serde_json::Value;

use crate::TelegramOperation;
use crate::parsing::{any_message_of, message_of, sender_of, telegram_chat_id};

/// The chat and the person of an update. Telegram vouches for the ids. The names can change at any time: decide with the ids.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TelegramOrigin {
    /// The chat. In a private chat it is the id of the person.
    pub chat_id: i64,
    /// The kind of the chat: `private`, `group` or `supergroup`.
    pub chat_type: String,
    /// The person.
    pub user_id: i64,
    /// The name of the person, when there is one.
    pub username: Option<String>,
    /// The topic, when the chat has topics.
    pub topic: Option<i64>,
}

impl TelegramOrigin {
    /// None when no person wrote it: a bot, a channel, or an admin without a name. Many people can stand behind one of them, and a
    /// bot could talk to this one without an end.
    pub(crate) fn of(update: &Value) -> Option<Self> {
        let sender = sender_of(update)?;
        let by_person = sender.get("is_bot") != Some(&Value::Bool(true));
        let for_chat = message_of(update).is_some_and(|new| new.get("sender_chat").is_some());
        if !by_person || for_chat {
            return None;
        }
        let message = any_message_of(update)?;
        let in_topic = message.get("is_topic_message") == Some(&Value::Bool(true));
        let topic = message.get("message_thread_id").filter(|_| in_topic);
        let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
        Some(Self {
            chat_id: telegram_chat_id(update)?,
            chat_type: text(message.pointer("/chat/type")).unwrap_or_default(),
            user_id: sender.get("id")?.as_i64()?,
            username: text(sender.get("username")),
            topic: topic.and_then(Value::as_i64),
        })
    }

    /// True in a chat with only one person.
    #[must_use]
    pub fn is_private(&self) -> bool {
        self.chat_type == "private"
    }

    /// Each person has conversations of their own, also in a group.
    pub(crate) fn owner(&self, bot_id: i64) -> Result<Owner> {
        let (chat, user) = (self.chat_id, self.user_id);
        Owner::new(format!("telegram:{bot_id}:{chat}:{user}"))
    }

    /// The same person in all chats of a bot.
    pub(crate) fn person(&self, bot_id: i64) -> Result<Owner> {
        Owner::new(format!("telegram:{bot_id}:{}", self.user_id))
    }

    pub(crate) fn session_id(&self) -> String {
        let topic = self.topic.map(|topic| format!("topic:{topic}"));
        topic.unwrap_or_else(|| "chat".to_owned())
    }

    /// A new message to this place.
    pub(crate) fn say(&self, text: &str) -> TelegramOperation {
        let fields = [("chat_id", self.chat_id.into()), ("text", text.into())];
        self.here(TelegramOperation::new("sendMessage", fields))
    }

    /// Puts a new message into the topic of the person.
    pub(crate) fn here(&self, operation: TelegramOperation) -> TelegramOperation {
        operation.with("message_thread_id", self.topic)
    }
}

/// Which chats reach the agent. There is no default: everybody can find a bot and write to it.
#[derive(Clone)]
pub struct ChatRule(Arc<Rule>);

type Rule = dyn Fn(&TelegramOrigin) -> bool + Send + Sync;

impl ChatRule {
    /// Only the updates for which the rule says yes.
    pub fn new(rule: impl Fn(&TelegramOrigin) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(rule))
    }

    /// Only the chats with these ids. Each member of an allowed group reaches the agent.
    pub fn chats(ids: impl IntoIterator<Item = i64>) -> Self {
        let ids: std::collections::HashSet<_> = ids.into_iter().collect();
        Self::new(move |origin| ids.contains(&origin.chat_id))
    }

    pub(crate) fn allows(&self, origin: &TelegramOrigin) -> bool {
        (self.0)(origin)
    }
}

impl fmt::Debug for ChatRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ChatRule")
    }
}
