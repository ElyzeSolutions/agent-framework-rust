//! A server asks the person for something: the fields of a form, or to open an address.
//!
//! A server is a stranger. Its question reaches the person only through a function of the program, with the name of the server.

mod address;

pub use address::ElicitationAddress;

use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Values};
use serde_json::{Value, json};

use crate::McpError;
use crate::schema_check::SchemaCheck;

/// The code of JSON-RPC for a question that is wrong.
const INVALID_PARAMS: i64 = -32602;
/// The code of JSON-RPC for a failure in this program.
const INTERNAL_ERROR: i64 = -32603;

/// Brings the question of a server to the person, and the answer back.
pub trait ElicitationHandler: Send + Sync {
    /// Asks the person.
    ///
    /// Several questions can be open at the same time. When nobody waits for the answer any more, the future is dropped: take the question
    /// from the screen then.
    ///
    /// # Errors
    ///
    /// The question did not reach the person. The server gets a fixed text, and the call of the program ends with this error.
    fn ask<'a>(
        &'a self,
        question: &'a ElicitationRequest,
    ) -> BoxFuture<'a, Result<ElicitationAnswer>>;
}

impl<F, B> ElicitationHandler for F
where
    F: Fn(ElicitationRequest) -> B + Send + Sync,
    B: Future<Output = Result<ElicitationAnswer>> + Send + 'static,
{
    fn ask<'a>(
        &'a self,
        question: &'a ElicitationRequest,
    ) -> BoxFuture<'a, Result<ElicitationAnswer>> {
        Box::pin(self(question.clone()))
    }
}

/// A question of a server to the person. All texts are of the server: nobody checked them.
#[derive(Clone)]
#[non_exhaustive]
pub struct ElicitationRequest {
    /// The name of the server in this program. A screen must show it, so that the person knows who asks.
    pub server: String,
    /// The person of the connection, when the [`Credentials`](crate::Credentials) name one. Only this person may see the question.
    pub person: Option<String>,
    /// The values of the run whose call needs the answer. They say whom to ask when several persons share the connection.
    ///
    /// `None`: the server has a protocol before 2026-07-28, which does not say what call a question belongs to. A program with several persons
    /// on one connection must decline then.
    pub values: Option<Values>,
    /// What the server says to the person.
    pub message: String,
    /// What the server wants.
    pub wants: ElicitationWants,
}

/// What a server wants from the person.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub enum ElicitationWants {
    /// The fields of a form. This is the JSON schema: an object with simple values. A field can have a `title`, a `description` and a
    /// `default`. A server may not ask for a password or another secret here.
    Form(JsonMap),
    /// The person opens an address and does something there, for example a sign-in at another service.
    Address(ElicitationAddress),
}

/// Without the texts: they can be private, and a question can be in a log.
impl fmt::Debug for ElicitationWants {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Form(_) => f.write_str("Form(..)"),
            Self::Address(address) => address.fmt(f),
        }
    }
}

impl fmt::Debug for ElicitationRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ElicitationRequest")
            .field("server", &self.server)
            .field("wants", &self.wants)
            .finish_non_exhaustive()
    }
}

impl ElicitationRequest {
    /// A question without a person and values, for a test of a screen.
    #[must_use]
    pub fn new(
        server: impl Into<String>,
        message: impl Into<String>,
        wants: ElicitationWants,
    ) -> Self {
        Self {
            server: server.into(),
            person: None,
            values: None,
            message: message.into(),
            wants,
        }
    }

    /// The question as one text for a simple screen. It says that another program asks, and which one. Signs that change a screen are taken
    /// out of the text of the server.
    ///
    /// The fields of a form are not in it.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = format!(
            "The MCP server '{}' asks you something. This is the text of another program, and nobody checked it:",
            plain(&self.server)
        );
        for line in self.message.lines() {
            text.push_str("\n> ");
            text.push_str(&plain(line));
        }
        if let ElicitationWants::Address(address) = &self.wants {
            let (host, url) = (&address.host, &address.url);
            let link = format!("\nIt wants you to open an address of '{host}': {url}");
            text.push_str(&link);
            if address.has_foreign_letters() {
                text.push_str(
                    "\nThe name of this host has foreign letters. They can look like the ones of a name that you know.",
                );
            }
        }
        text
    }
}

/// The text without signs that change a screen or the direction of the text.
fn plain(text: &str) -> String {
    let is_hidden = |sign: char| {
        sign.is_control()
            || matches!(sign, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    text.chars().filter(|sign| !is_hidden(*sign)).collect()
}

/// What the person answers.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub enum ElicitationAnswer {
    /// The fields of the form. For an address they do not count: the person agreed to open it.
    Accept(JsonMap),
    /// The person said no.
    Decline,
    /// The person closed the question without an answer.
    Cancel,
}

/// Without the fields: they are private.
impl fmt::Debug for ElicitationAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Accept(_) => "Accept(..)",
            Self::Decline => "Decline",
            Self::Cancel => "Cancel",
        })
    }
}

/// Lets a server ask the person. Without it a server gets a no to each question.
#[derive(Clone)]
pub struct Elicitation {
    handler: Arc<dyn ElicitationHandler>,
    has_addresses: bool,
    max_questions: Option<NonZeroU32>,
}

impl Elicitation {
    /// Gives the questions with a form to this function. A server hears that the program shows only forms.
    #[must_use]
    pub fn new(handler: impl ElicitationHandler + 'static) -> Self {
        Self {
            handler: Arc::new(handler),
            has_addresses: false,
            max_questions: NonZeroU32::new(25),
        }
    }

    /// Takes questions with an address too.
    ///
    /// The program must show the person the whole address and ask before it opens the address, and it must open it in a browser, where neither the
    /// program nor a model can read what the person does. The server gets the yes, not the end of the work there.
    #[must_use]
    pub const fn with_addresses(mut self) -> Self {
        self.has_addresses = true;
        self
    }

    /// The most questions of one connection. The default is 25. The server gets a no to each one after that.
    #[must_use]
    pub fn max_questions(mut self, limit: impl Into<Option<NonZeroU32>>) -> Self {
        self.max_questions = limit.into();
        self
    }

    pub(crate) const fn takes_addresses(&self) -> bool {
        self.has_addresses
    }
}

impl fmt::Debug for Elicitation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Elicitation")
            .field("has_addresses", &self.has_addresses)
            .field("max_questions", &self.max_questions)
            .finish_non_exhaustive()
    }
}

/// Answers the questions of one connection.
pub(crate) struct Elicitor {
    server: String,
    settings: Option<Elicitation>,
    questions: AtomicU32,
}

/// Why a question has no answer. The text for the server is fixed in this program.
#[derive(Debug)]
pub(crate) enum NoAnswer {
    /// The question is wrong. The text is about what the server sent.
    Wrong(&'static str),
    /// The program could not ask, or its answer does not match the form.
    Failed(Error),
}

impl NoAnswer {
    /// What goes to the server.
    pub(crate) fn for_server(&self) -> McpError {
        match self {
            Self::Wrong(text) => McpError::rpc(INVALID_PARAMS, *text),
            Self::Failed(_) => {
                McpError::rpc(INTERNAL_ERROR, "The person could not answer the question.")
            }
        }
    }

    /// The error of the call of the program that needed the answer.
    pub(crate) fn for_program(&self) -> McpError {
        match self {
            Self::Wrong(_) => self.for_server(),
            Self::Failed(cause) => {
                let text = format!(
                    "The question of the server has no answer: {}",
                    cause.message()
                );
                McpError::rpc(INTERNAL_ERROR, text)
            }
        }
    }
}

impl Elicitor {
    pub(crate) fn new(server: &str, settings: Option<Elicitation>) -> Self {
        Self {
            server: server.to_owned(),
            settings,
            questions: AtomicU32::new(0),
        }
    }

    /// Answers a question. Both sides are JSON of the protocol.
    pub(crate) async fn answer(
        &self,
        question: JsonMap,
        person: Option<String>,
        values: Option<Values>,
    ) -> Result<JsonMap, NoAnswer> {
        let Some(settings) = &self.settings else {
            return Ok(result("decline"));
        };
        let wants = self.read(settings, &question)?;
        let Some(wants) = wants else {
            return Ok(result("decline"));
        };
        if !self.count(settings.max_questions) {
            let server = self.server.as_str();
            tracing::warn!(
                server,
                "an MCP server asks too many questions, the next ones get a no"
            );
            return Ok(result("decline"));
        }
        let message = question.get("message").and_then(Value::as_str);
        let question = ElicitationRequest {
            server: self.server.clone(),
            person,
            values,
            message: message.unwrap_or_default().to_owned(),
            wants,
        };
        let answer = settings.handler.ask(&question).await;
        let fields = match answer.map_err(|cause| self.failed(cause))? {
            ElicitationAnswer::Accept(fields) => fields,
            ElicitationAnswer::Decline => return Ok(result("decline")),
            ElicitationAnswer::Cancel => return Ok(result("cancel")),
        };
        let mut accepted = result("accept");
        if let ElicitationWants::Form(schema) = question.wants {
            let fields = Value::Object(fields);
            let schema = Value::Object(schema);
            let checked = SchemaCheck::default().check(&schema, fields.clone()).await;
            checked.map_err(|problem| {
                let text = format!("The answer does not match the form of the server: {problem}.");
                self.failed(Error::new(ErrorKind::InvalidValue, text))
            })?;
            accepted.insert("content".to_owned(), fields);
        }
        Ok(accepted)
    }

    fn failed(&self, cause: Error) -> NoAnswer {
        let (server, kind) = (self.server.as_str(), cause.kind());
        tracing::warn!(server, ?kind, "the question of an MCP server failed");
        NoAnswer::Failed(cause)
    }

    /// What the server wants. `None`: the program does not take it.
    fn read(
        &self,
        settings: &Elicitation,
        question: &JsonMap,
    ) -> Result<Option<ElicitationWants>, NoAnswer> {
        match question.get("mode").map(Value::as_str) {
            // Without a mode it is a form.
            None | Some(Some("form")) => match question.get("requestedSchema") {
                Some(Value::Object(schema)) => Ok(Some(ElicitationWants::Form(schema.clone()))),
                _ => Err(NoAnswer::Wrong("The question has no schema for its form.")),
            },
            Some(Some("url")) if !settings.has_addresses => Ok(None),
            Some(Some("url")) => {
                let url = question.get("url").and_then(Value::as_str);
                let address = url.and_then(ElicitationAddress::read);
                if address.is_none() {
                    let server = self.server.as_str();
                    // Without the address: it can have a secret.
                    tracing::warn!(
                        server,
                        "an MCP server wants the person to open an unsafe address"
                    );
                }
                Ok(address.map(ElicitationWants::Address))
            }
            _ => Err(NoAnswer::Wrong("The question is of an unknown kind.")),
        }
    }

    /// Counts a question. `false`: the limit is reached.
    fn count(&self, limit: Option<NonZeroU32>) -> bool {
        let limit = limit.map_or(u32::MAX, NonZeroU32::get);
        let next = |count| (count < limit).then_some(count + 1);
        let count = self
            .questions
            .try_update(Ordering::AcqRel, Ordering::Acquire, next);
        count.is_ok()
    }
}

/// An answer without fields.
pub(crate) fn result(action: &str) -> JsonMap {
    JsonMap::from_iter([("action".to_owned(), json!(action))])
}
