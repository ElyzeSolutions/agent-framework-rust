//! Calls of the Bot API.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Secret};
use agent_framework_transport::{
    HttpTransport, Transport, TransportErrorKind, TransportRequest, TransportResponse, encoded,
};
use bytes::Bytes;
use http::{HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::token::has_bot_token;
use crate::{ResolveFileUrl, TelegramFile, TelegramOperation};

const SERVICE: &str = "https://api.telegram.org";
/// The longest silence of Telegram.
const SILENCE: Duration = Duration::from_secs(30);
/// An answer of a method has at most one message.
const LONGEST_ANSWER: usize = 1024 * 1024;
const LONGEST_REASON: usize = 300;
/// How often a call goes out when Telegram says "later", and the longest time that it may ask for.
const TRIES: u32 = 3;
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// Telegram refused a call. It is a cause of the [`Error`]: look for it with [`Error::downcast_ref`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TelegramRefusal {
    /// The code. It is a status of HTTP.
    pub code: u16,
    /// The reason in the words of Telegram.
    pub description: String,
    /// How long the bot must wait before the next call.
    pub retry_after: Option<Duration>,
}

impl fmt::Display for TelegramRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Telegram refused the call ({}): {}",
            self.code, self.description
        )
    }
}

impl std::error::Error for TelegramRefusal {}

/// Sends calls to Telegram for one bot. A clone is the same bot.
///
/// The token is a part of the address at Telegram, and nowhere else: not in an error, a log line, a request that a transport of the
/// program sees, or `Debug`.
///
/// With [`telegram_to_run`](crate::telegram_to_run) it also loads the files that people send. The agent gets them inside of the
/// message.
#[derive(Clone)]
pub struct TelegramBot(Arc<Inner>);

struct Inner {
    id: i64,
    methods: Arc<dyn Transport>,
    files: Arc<dyn Transport>,
    longest_file: usize,
    username: OnceCell<String>,
}

impl fmt::Debug for TelegramBot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramBot")
            .field("id", &self.0.id)
            .finish_non_exhaustive()
    }
}

impl TelegramBot {
    /// The largest file that the bot loads when nobody chose another limit: 5 MiB.
    pub const DEFAULT_LONGEST_FILE: usize = 5 * 1024 * 1024;

    /// The bot with this token.
    ///
    /// # Errors
    ///
    /// The text is no token, or the TLS library does not start.
    pub fn new(token: &Secret) -> Result<Self> {
        let id = id_of(token.expose()).ok_or_else(|| {
            let text = "The token of a Telegram bot is a number, a colon and a secret.";
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        let below = |folder: &str| {
            let address = format!("{SERVICE}{folder}/bot{}", token.expose());
            // The cause is left out: it can show the address.
            let transport = HttpTransport::new(&address).map_err(|_| {
                let text = "The HTTP client for Telegram did not start.";
                Error::new(ErrorKind::Integration, text)
            })?;
            Ok::<_, Error>(Arc::new(transport.with_silence(SILENCE)))
        };
        Ok(Self::with_transports(id, below("")?, below("/file")?))
    }

    /// A bot with the transports of your program, for example with a proxy or a server of your own.
    ///
    /// `methods` sends below `https://api.telegram.org/bot<token>` and `files` below `https://api.telegram.org/file/bot<token>`. The
    /// transports know the token, the requests do not have it.
    pub fn with_transports(
        bot_id: i64,
        methods: Arc<dyn Transport>,
        files: Arc<dyn Transport>,
    ) -> Self {
        Self(Arc::new(Inner {
            id: bot_id,
            methods,
            files,
            longest_file: Self::DEFAULT_LONGEST_FILE,
            username: OnceCell::new(),
        }))
    }

    /// Sets the largest file that the bot loads, in bytes. Telegram gives no file above 20 MB.
    #[must_use]
    pub fn with_longest_file(self, longest_file: usize) -> Self {
        Self(Arc::new(Inner {
            id: self.0.id,
            methods: Arc::clone(&self.0.methods),
            files: Arc::clone(&self.0.files),
            longest_file,
            username: OnceCell::new(),
        }))
    }

    /// The id of the bot.
    #[must_use]
    pub fn id(&self) -> i64 {
        self.0.id
    }

    /// The name of the bot, without `@`. The first call asks Telegram.
    ///
    /// # Errors
    ///
    /// Telegram did not answer, or the bot has no name.
    pub async fn username(&self) -> Result<&str> {
        let ask = || async {
            let me = self.post("getMe", &json!({})).await?;
            let name = me.get("username").and_then(Value::as_str);
            name.map(str::to_owned).ok_or_else(|| unusable("getMe"))
        };
        Ok(self.0.username.get_or_try_init(ask).await?)
    }

    /// Sends a call and gives the field `result` of the answer.
    ///
    /// When Telegram asks for a short pause, the call waits and goes out again. A call without an answer is not repeated, because
    /// Telegram can have done it. A change that changes nothing is no error.
    ///
    /// # Errors
    ///
    /// Telegram refused the call, see [`TelegramRefusal`], or there was no answer.
    pub async fn call(&self, operation: &TelegramOperation) -> Result<Value> {
        let mut tries = 1;
        loop {
            let error = match self.call_once(operation).await {
                Ok(result) => return Ok(result),
                Err(error) => error,
            };
            match pause_of(&error).filter(|pause| *pause <= LONGEST_WAIT) {
                Some(pause) if tries < TRIES => tokio::time::sleep(pause).await,
                _ => return Err(error),
            }
            tries += 1;
        }
    }

    /// The same as [`call`](Self::call), without a second try.
    pub(crate) async fn call_once(&self, operation: &TelegramOperation) -> Result<Value> {
        let result = self.post(operation.method, &operation.payload).await;
        result.or_else(|error| {
            let refusal = error.downcast_ref::<TelegramRefusal>();
            let is_same = refusal.is_some_and(|refusal| {
                operation.method == "editMessageText"
                    && refusal.description.contains("message is not modified")
            });
            if is_same { Ok(Value::Null) } else { Err(error) }
        })
    }

    /// Tells Telegram to send updates to this address, with this secret in a header.
    pub(crate) async fn set_webhook(&self, address: &str, secret: &Secret) -> Result<()> {
        if !address.starts_with("https://") || has_bot_token(address) {
            let text = "The address of a webhook starts with https:// and has no token of a bot.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let body = json!({
            "url": address,
            "secret_token": secret.expose(),
            "allowed_updates": ["message", "edited_message", "callback_query"],
        });
        self.post("setWebhook", &body).await?;
        Ok(())
    }

    /// Loads a file that a person sent. There is none when it is larger than the bot loads.
    ///
    /// # Errors
    ///
    /// Telegram does not know the file, or it did not arrive.
    pub async fn load(&self, file_id: &str) -> Result<Option<Bytes>> {
        let file = self.post("getFile", &json!({"file_id": file_id})).await;
        let file = match file {
            Err(error) if is_too_big(&error) => return Ok(None),
            file => file?,
        };
        let Some(path) = file.get("file_path").and_then(Value::as_str) else {
            return Ok(None);
        };
        let size = file.get("file_size").and_then(Value::as_u64);
        let longest = self.0.longest_file;
        if size.is_some_and(|size| usize::try_from(size).is_ok_and(|size| size > longest)) {
            return Ok(None);
        }
        let path = safe_path(path).ok_or_else(|| unusable("getFile"))?;
        let request = TransportRequest::new(Method::GET, path, Bytes::new());
        let answer = send(&*self.0.files, request).await?;
        if answer.status != StatusCode::OK {
            let refusal = TelegramRefusal {
                code: answer.status.as_u16(),
                description: "the file did not load".to_owned(),
                retry_after: None,
            };
            return Err(refused(refusal));
        }
        match answer.body.read(longest).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == TransportErrorKind::TooLong => Ok(None),
            Err(error) => Err(no_answer(error)),
        }
    }

    async fn post(&self, method: &str, body: &impl serde::Serialize) -> Result<Value> {
        let mut request = TransportRequest::new(Method::POST, method, serde_json::to_vec(body)?);
        let json = HeaderValue::from_static("application/json");
        request.headers.insert(header::CONTENT_TYPE, json);
        let answer = send(&*self.0.methods, request).await?;
        let status = answer.status;
        let body = answer.body.read(LONGEST_ANSWER).await.map_err(no_answer)?;
        let mut body: Value = serde_json::from_slice(&body).unwrap_or_default();
        if status.is_success() && body.get("ok") == Some(&Value::Bool(true)) {
            return Ok(body.get_mut("result").map_or_default(Value::take));
        }
        if status.is_success() && body.get("ok").is_none() {
            return Err(unusable(method));
        }
        Err(refused(refusal_of(status, &body)))
    }
}

impl ResolveFileUrl for TelegramBot {
    fn resolve(&self, file: TelegramFile) -> BoxFuture<'_, Result<Option<String>>> {
        Box::pin(async move {
            let bytes = self.load(&file.file_id).await?;
            let content = bytes.map(|bytes| Content::data(bytes, file.media_type));
            Ok(content.and_then(|content| Some(content.as_media()?.uri.clone())))
        })
    }
}

/// The number in front of a token. A sign that would change the address makes it wrong.
fn id_of(token: &str) -> Option<i64> {
    let (id, secret) = token.split_once(':')?;
    let is_part = |byte: u8| byte.is_ascii_alphanumeric() || b"_-".contains(&byte);
    let is_good = id.bytes().all(|byte| byte.is_ascii_digit())
        && !secret.is_empty()
        && secret.bytes().all(is_part);
    is_good.then(|| id.parse().ok()).flatten()
}

/// The path of a file, or nothing when it leads out of the folder of the bot.
fn safe_path(path: &str) -> Option<String> {
    let steps = path.split('/').map(|step| {
        let is_step = !matches!(step, "" | "." | "..");
        is_step.then(|| encoded(step))
    });
    Some(steps.collect::<Option<Vec<_>>>()?.join("/"))
}

async fn send(transport: &dyn Transport, request: TransportRequest) -> Result<TransportResponse> {
    transport.send(request).await.map_err(no_answer)
}

fn no_answer(error: agent_framework_transport::TransportError) -> Error {
    Error::new(ErrorKind::Integration, "Telegram did not answer.").with_source(error)
}

fn unusable(method: &str) -> Error {
    let text = format!("Telegram gave an answer to {method} that nobody can use.");
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}

fn refusal_of(status: StatusCode, body: &Value) -> TelegramRefusal {
    let code = body.get("error_code").and_then(Value::as_u64);
    let code = code.and_then(|code| u16::try_from(code).ok());
    let reason = body.get("description").and_then(Value::as_str);
    let reason = reason.unwrap_or("no reason");
    // A server between the bot and Telegram can repeat the address.
    let description = if has_bot_token(reason) {
        "the reason has a token and is not shown".to_owned()
    } else {
        reason.chars().take(LONGEST_REASON).collect()
    };
    let pause = body.pointer("/parameters/retry_after");
    TelegramRefusal {
        code: code.unwrap_or(status.as_u16()),
        description,
        retry_after: pause.and_then(Value::as_u64).map(Duration::from_secs),
    }
}

fn refused(refusal: TelegramRefusal) -> Error {
    let kind = match refusal.code {
        400 | 404 | 413 => ErrorKind::IntegrationInvalidRequest,
        401 | 403 => ErrorKind::IntegrationInvalidAuth,
        _ => ErrorKind::Integration,
    };
    Error::new(kind, "Telegram refused a call.").with_source(refusal)
}

/// How long Telegram asks the bot to wait.
pub(crate) fn pause_of(error: &Error) -> Option<Duration> {
    error.downcast_ref::<TelegramRefusal>()?.retry_after
}

fn is_too_big(error: &Error) -> bool {
    let refusal = error.downcast_ref::<TelegramRefusal>();
    refusal.is_some_and(|refusal| refusal.description.contains("file is too big"))
}
