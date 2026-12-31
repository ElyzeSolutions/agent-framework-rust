//! Reads the fields of an update of the Bot API.

use serde_json::Value;

/// Fields of a message that hold a file, and the type of a file that names none.
const FILES: [(&str, &str); 4] = [
    ("document", "application/octet-stream"),
    ("voice", "audio/ogg"),
    ("audio", "audio/mpeg"),
    ("video", "video/mp4"),
];

/// A file that a person sent. Its bytes are still at Telegram.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TelegramFile {
    /// The id for the method `getFile` of the Bot API.
    pub file_id: String,
    /// The type of the file. For a document, the app of the sender chose it.
    pub media_type: String,
}

impl TelegramFile {
    /// A file with its id at Telegram.
    #[must_use]
    pub fn new(file_id: impl Into<String>, media_type: impl Into<String>) -> Self {
        Self {
            file_id: file_id.into(),
            media_type: media_type.into(),
        }
    }
}

fn object<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|value| value.is_object())
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}

/// The new or changed message of an update.
pub(crate) fn message_of(update: &Value) -> Option<&Value> {
    object(update, "message").or_else(|| object(update, "edited_message"))
}

/// The message of an update, or the one whose button a person pressed.
pub(crate) fn any_message_of(update: &Value) -> Option<&Value> {
    message_of(update).or_else(|| object(object(update, "callback_query")?, "message"))
}

/// Who wrote the message or pressed the button.
pub(crate) fn sender_of(update: &Value) -> Option<&Value> {
    let source = object(update, "callback_query").or_else(|| message_of(update));
    object(source?, "from")
}

/// The chat of an update: of its message, or of the message whose button a person pressed.
#[must_use]
pub fn telegram_chat_id(update: &Value) -> Option<i64> {
    object(any_message_of(update)?, "chat")?.get("id")?.as_i64()
}

/// An id for the session of an update: `telegram:<bot>:<user>` in a private chat and `telegram:<bot>:<chat>` in each other chat.
///
/// All members of a group share this id. There is none when the update does not say who it is from.
#[must_use]
pub fn telegram_session_id(update: &Value, bot_id: i64) -> Option<String> {
    let chat = telegram_chat_id(update)?;
    let is_private = text(object(any_message_of(update)?, "chat")?, "type") == Some("private");
    let place = if is_private {
        sender_of(update)?.get("id")?.as_i64()?
    } else {
        chat
    };
    Some(format!("telegram:{bot_id}:{place}"))
}

/// The id of a pressed button. The program answers it with `answerCallbackQuery`, else the button shows that it still waits.
#[must_use]
pub fn telegram_callback_query_id(update: &Value) -> Option<&str> {
    text(object(update, "callback_query")?, "id")
}

/// The command at the start of a text, of the data of a button, or of the text below a file. `/name@bot more` becomes `/name more`.
///
/// With the name of your bot, a command for another bot gives nothing. Capital letters do not matter in it.
#[must_use]
pub fn telegram_command(update: &Value, bot_username: Option<&str>) -> Option<String> {
    let command = Command::of(update)?;
    if bot_username.is_some_and(|name| !command.is_for(name)) {
        return None;
    }
    Some(command.normal())
}

/// A command and its parts.
pub(crate) struct Command<'a> {
    name: &'a str,
    /// The bot that the person named.
    pub(crate) bot: Option<&'a str>,
    rest: &'a str,
}

impl<'a> Command<'a> {
    pub(crate) fn of(update: &'a Value) -> Option<Self> {
        let message = message_of(update);
        let source = message
            .and_then(|message| text(message, "text"))
            .or_else(|| text(object(update, "callback_query")?, "data"))
            .or_else(|| text(message?, "caption"))?;
        let (name, rest) = word(source.strip_prefix('/')?);
        if name.is_empty() {
            return None;
        }
        let bot = rest.strip_prefix('@').map(word);
        let bot = bot.filter(|(bot, _)| !bot.is_empty());
        let (bot, rest) = bot.map_or((None, rest), |(bot, rest)| (Some(bot), rest));
        Some(Self { name, bot, rest })
    }

    /// True when the command names this bot, or none.
    pub(crate) fn is_for(&self, name: &str) -> bool {
        let name = name.trim_start_matches('@');
        self.bot.is_none_or(|bot| bot.eq_ignore_ascii_case(name))
    }

    pub(crate) fn normal(&self) -> String {
        format!("/{}{}", self.name, self.rest).trim_end().to_owned()
    }
}

/// Cuts after the letters, digits and `_` at the start.
fn word(text: &str) -> (&str, &str) {
    let is_part = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
    let end = text.find(|letter| !is_part(letter)).unwrap_or(text.len());
    text.split_at(end)
}

/// The file of an update or of a message. Of a photo it is the largest size.
#[must_use]
pub fn telegram_media_file(update_or_message: &Value) -> Option<TelegramFile> {
    let updates = ["message", "edited_message", "callback_query"];
    let is_update = updates
        .iter()
        .any(|key| update_or_message.get(key).is_some());
    let message = if is_update {
        any_message_of(update_or_message)?
    } else {
        update_or_message
    };
    photo(message).or_else(|| {
        FILES.iter().find_map(|(key, default)| {
            let file = object(message, key)?;
            let named = text(file, "mime_type").and_then(plain_type);
            Some(TelegramFile {
                file_id: text(file, "file_id")?.to_owned(),
                media_type: named.unwrap_or(default).to_owned(),
            })
        })
    })
}

fn photo(message: &Value) -> Option<TelegramFile> {
    let sizes = message.get("photo")?.as_array()?;
    let mut largest: Option<(u64, &Value)> = None;
    for size in sizes.iter().filter(|size| size.is_object()) {
        let area = area_of(size);
        if largest.is_none_or(|(before, _)| area > before) {
            largest = Some((area, size));
        }
    }
    Some(TelegramFile {
        file_id: text(largest?.1, "file_id")?.to_owned(),
        media_type: "image/jpeg".to_owned(),
    })
}

fn area_of(size: &Value) -> u64 {
    let number = |key| size.get(key).and_then(Value::as_u64);
    let area = || Some(number("width")?.saturating_mul(number("height")?));
    number("file_size").or_else(area).unwrap_or(0)
}

/// The type without its parameters. The app of the sender wrote it, so a text that is no type counts as absent: it goes into the
/// address of a file.
fn plain_type(named: &str) -> Option<&str> {
    let named = named.split(';').next()?.trim();
    let (top, sub) = named.split_once('/')?;
    let is_name = |name: &str| {
        let is_part = |letter: char| letter.is_ascii_alphanumeric() || "!#$&-^_.+".contains(letter);
        (1..=127).contains(&name.len()) && name.chars().all(is_part)
    };
    (is_name(top) && is_name(sub)).then_some(named)
}
