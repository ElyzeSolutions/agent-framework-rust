//! From an answer to calls of the Bot API.

use std::time::Duration;

use agent_framework_core::AgentStream;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{AgentResponse, ContentKind, JsonMap, Result};
use futures_core::Stream;
use futures_util::{StreamExt as _, stream};
use serde_json::Value;
use tokio::time::Instant;

/// The longest text of a message, in UTF-16 code units.
pub const TELEGRAM_MAX_TEXT_LENGTH: usize = 4096;
/// The longest text below a photo, in UTF-16 code units.
pub const TELEGRAM_MAX_CAPTION_LENGTH: usize = 1024;

const NO_RESPONSE: &str = "(no response)";

/// One call of the Bot API. The program sends it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TelegramOperation {
    /// The method, for example `sendMessage`.
    pub method: &'static str,
    /// The JSON body.
    pub payload: JsonMap,
}

impl TelegramOperation {
    /// A call of this method of the Bot API.
    #[must_use]
    pub fn new(method: &'static str, payload: JsonMap) -> Self {
        Self { method, payload }
    }

    pub(crate) fn new<const N: usize>(method: &'static str, payload: [(&str, Value); N]) -> Self {
        let payload = payload.map(|(name, value)| (name.to_owned(), value));
        Self {
            method,
            payload: JsonMap::from_iter(payload),
        }
    }

    pub(crate) fn with(mut self, name: &str, value: Option<impl Into<Value>>) -> Self {
        if let Some(value) = value {
            self.payload.insert(name.to_owned(), value.into());
        }
        self
    }
}

/// Cuts a text after this number of UTF-16 code units, and never inside of a letter.
fn cut(text: &str, limit: usize) -> &str {
    let mut units = 0;
    let end = text.char_indices().find(|(_, letter)| {
        units += letter.len_utf16();
        units > limit
    });
    let end = end.map_or(text.len(), |(end, _)| end);
    text.get(..end).unwrap_or(text)
}

/// The addresses of the images. An image inside of the answer has none that Telegram can load.
fn images(response: &AgentResponse) -> Vec<String> {
    let contents = response
        .messages
        .iter()
        .flat_map(|message| &message.contents);
    let image = contents.filter_map(|content| match &content.kind {
        ContentKind::Uri(media) if !media.uri.is_empty() => {
            let media_type = media.media_type.as_deref().unwrap_or_default();
            media_type.starts_with("image/").then(|| media.uri.clone())
        }
        _ => None,
    });
    image.collect()
}

fn text_or_notice(text: &str) -> &str {
    let text = if text.is_empty() { NO_RESPONSE } else { text };
    cut(text, TELEGRAM_MAX_TEXT_LENGTH)
}

/// Makes one message of a whole answer.
///
/// An answer with an image becomes a photo with the text below it. Only the first image counts. A text that is too long is cut.
#[must_use]
pub fn telegram_from_run(
    response: &AgentResponse,
    chat_id: i64,
    parse_mode: Option<&str>,
) -> TelegramOperation {
    mark_feature_used(features::HOSTING_TELEGRAM);
    let text = response.text();
    let chat = ("chat_id", Value::from(chat_id));
    let Some(photo) = images(response).into_iter().next() else {
        let text = Value::from(text_or_notice(&text));
        return TelegramOperation::new("sendMessage", [chat, ("text", text)])
            .with("parse_mode", parse_mode);
    };
    let caption = Some(cut(&text, TELEGRAM_MAX_CAPTION_LENGTH)).filter(|text| !text.is_empty());
    let parse_mode = parse_mode.filter(|_| caption.is_some());
    TelegramOperation::new("sendPhoto", [chat, ("photo", photo.into())])
        .with("caption", caption)
        .with("parse_mode", parse_mode)
}

/// The message that shows a stream while it grows. The program sent it before.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct StreamedMessage {
    /// The chat of the message.
    pub chat_id: i64,
    /// The message.
    pub message_id: i64,
    /// Its text now. Telegram refuses a change that changes nothing.
    pub initial_text: Option<String>,
    /// How Telegram reads the last text, for example `HTML`. The texts before it can be cut in the middle of a mark, so they are plain.
    pub parse_mode: Option<String>,
    /// The shortest time between two changes. An update that comes earlier waits for the next one. Without it, each update is a change.
    pub interval: Option<Duration>,
}

impl StreamedMessage {
    /// A message that this program sent.
    #[must_use]
    pub fn new(chat_id: i64, message_id: i64) -> Self {
        Self {
            chat_id,
            message_id,
            initial_text: None,
            parse_mode: None,
            interval: None,
        }
    }

    pub(crate) fn change(&self, text: &str) -> TelegramOperation {
        let fields = [
            ("chat_id", self.chat_id.into()),
            ("message_id", self.message_id.into()),
            ("text", text.into()),
        ];
        TelegramOperation::new("editMessageText", fields)
    }
}

/// Makes calls of the Bot API of a stream: the message grows with the text, and each image follows as a photo.
///
/// An answer with images and without a text deletes the message. An error of the run is the last item.
pub fn telegram_from_streaming_run(
    stream: AgentStream,
    message: StreamedMessage,
) -> impl Stream<Item = Result<TelegramOperation>> + Send {
    mark_feature_used(features::HOSTING_TELEGRAM);
    let shown = message.initial_text.as_deref().unwrap_or_default();
    let growing = Growing {
        shown: cut(shown, TELEGRAM_MAX_TEXT_LENGTH).to_owned(),
        text: String::new(),
        is_full: false,
        changed: None,
        message,
    };
    let start = Some((stream, growing));
    let steps = stream::unfold(start, |state| async move {
        let (mut stream, mut growing) = state?;
        loop {
            match stream.next().await {
                Some(Ok(update)) => {
                    if let Some(change) = growing.add(&update.text()) {
                        return Some((vec![Ok(change)], Some((stream, growing))));
                    }
                }
                Some(Err(error)) => return Some((vec![Err(error)], None)),
                None => break,
            }
        }
        let last = match stream.finish().await {
            Ok(response) => growing.end(&response).into_iter().map(Ok).collect(),
            Err(error) => vec![Err(error)],
        };
        Some((last, None))
    });
    steps.flat_map(stream::iter)
}

/// The text so far, and what the person sees of it.
struct Growing {
    message: StreamedMessage,
    text: String,
    /// The text is as long as a message can be, so the rest does not count.
    is_full: bool,
    shown: String,
    changed: Option<Instant>,
}

impl Growing {
    fn add(&mut self, new: &str) -> Option<TelegramOperation> {
        if new.is_empty() || self.is_full {
            return None;
        }
        self.text.push_str(new);
        let end = cut(&self.text, TELEGRAM_MAX_TEXT_LENGTH).len();
        self.is_full = end < self.text.len();
        self.text.truncate(end);
        if self.text == self.shown {
            return None;
        }
        let now = Instant::now();
        let is_early = |(before, interval)| now.duration_since(before) < interval;
        if self
            .changed
            .zip(self.message.interval)
            .is_some_and(is_early)
        {
            return None;
        }
        self.changed = Some(now);
        self.shown.clone_from(&self.text);
        Some(self.message.change(&self.shown))
    }

    fn end(self, response: &AgentResponse) -> Vec<TelegramOperation> {
        let (text, images) = (response.text(), images(response));
        let message = &self.message;
        let chat = || ("chat_id", Value::from(message.chat_id));
        let mut last = Vec::new();
        if text.is_empty() && !images.is_empty() {
            let fields = [chat(), ("message_id", message.message_id.into())];
            last.push(TelegramOperation::new("deleteMessage", fields));
        } else {
            let text = text_or_notice(&text);
            let parse_mode = message.parse_mode.as_deref();
            if text != self.shown || parse_mode.is_some() {
                last.push(message.change(text).with("parse_mode", parse_mode));
            }
        }
        let photos = images
            .into_iter()
            .map(|image| TelegramOperation::new("sendPhoto", [chat(), ("photo", image.into())]));
        last.extend(photos);
        last
    }
}
