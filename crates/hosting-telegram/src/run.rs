//! From an update to a run.

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result, Role};
use agent_framework_core::{BoxFuture, RunRequest};
use serde_json::Value;

use crate::TelegramFile;
use crate::parsing::{message_of, telegram_media_file};
use crate::token::has_bot_token;

/// Finds the address of a file that a person sent. An async function with a [`TelegramFile`] is one.
///
/// The address becomes a part of the message, so the model service and the store of the session get it. Never give the address of the
/// Bot API: it has the token of the bot. Load the file and give a `data:` address, or give an address without a secret.
pub trait ResolveFileUrl: Send + Sync {
    /// The address, or nothing when the agent shall not see this file.
    ///
    /// # Errors
    ///
    /// The file cannot be loaded.
    fn resolve(&self, file: TelegramFile) -> BoxFuture<'_, Result<Option<String>>>;
}

impl<F, B> ResolveFileUrl for F
where
    F: Fn(TelegramFile) -> B + Send + Sync,
    B: Future<Output = Result<Option<String>>> + Send + 'static,
{
    fn resolve(&self, file: TelegramFile) -> BoxFuture<'_, Result<Option<String>>> {
        Box::pin(self(file))
    }
}

/// Makes a run of an update: a new message, a changed message or a pressed button.
///
/// The text of a message comes after its file. The data of a button is a text of the person. The request has no session: the program
/// chooses it, for example with [`telegram_session_id`](crate::telegram_session_id).
///
/// Without `files`, the agent sees only texts.
///
/// # Errors
///
/// The update has nothing for an agent, its only content is a file without an address, or the address has the token of a bot. The error
/// does not repeat the address.
pub async fn telegram_to_run(
    update: &Value,
    files: Option<&dyn ResolveFileUrl>,
) -> Result<RunRequest> {
    mark_feature_used(features::HOSTING_TELEGRAM);
    let contents = if let Some(message) = message_of(update) {
        contents_of(message, files).await?
    } else {
        let data = update.pointer("/callback_query/data");
        let data = data.and_then(Value::as_str).filter(|data| !data.is_empty());
        let data = data.ok_or_else(|| {
            invalid("Telegram update has no actionable `message`, `edited_message`, or `callback_query.data`.")
        })?;
        vec![Content::text(data)]
    };
    Ok(RunRequest::new(Message::new(Role::USER, contents)))
}

async fn contents_of(message: &Value, files: Option<&dyn ResolveFileUrl>) -> Result<Vec<Content>> {
    let given = |key| message.get(key)?.as_str().filter(|text| !text.is_empty());
    let text = given("text").or_else(|| given("caption"));
    let mut contents = Vec::new();
    if let Some(file) = telegram_media_file(message) {
        let media_type = file.media_type.clone();
        let address = match files {
            Some(files) => files.resolve(file).await?,
            None => None,
        };
        if let Some(address) = address.filter(|address| !address.is_empty()) {
            check(&address)?;
            contents.push(Content::uri(address, Some(&media_type))?);
        } else if text.is_none() {
            return Err(invalid(
                "Cannot resolve the file of the Telegram message, and the message has no text or caption to use instead.",
            ));
        }
    }
    contents.extend(text.map(Content::text));
    if contents.is_empty() {
        return Err(invalid(
            "Telegram message has no text, caption, or resolvable media to convert to a run.",
        ));
    }
    Ok(contents)
}

/// The bytes of a `data:` address are a file and no secret.
fn check(address: &str) -> Result<()> {
    let is_data = address
        .get(..5)
        .is_some_and(|start| start.eq_ignore_ascii_case("data:"));
    if !is_data && has_bot_token(address) {
        let text = "The address of a file contains a Telegram bot token. Load the file and give a data: URI, or give an address \
                    without a secret.";
        return Err(Error::new(ErrorKind::Other, text));
    }
    Ok(())
}

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
