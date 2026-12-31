//! Texts that a function of the program finds.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::{
    ArgumentError, BoxFuture, ContextProvider, FinishedTurn, Tool, ToolContext, ToolError, Turn,
};
use agent_framework_types::{JsonMap, Message, Raw, Result, Role};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::{Level, enabled, error, info, trace};

use super::log_data::LogData;
use super::messages::{MessageFilter, chosen, text_of};

const PROMPT: &str = "## Additional Context\nConsider the following information from source documents when responding to the user:";
const CITATIONS: &str = "Include citations to the source document with document name and link if document name and link is available.";

type SearchText =
    Arc<dyn Fn(String) -> BoxFuture<'static, Result<Vec<TextSearchResult>>> + Send + Sync>;
type Format = Arc<dyn Fn(&[TextSearchResult]) -> String + Send + Sync>;

/// One text of a [`TextSearch`].
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct TextSearchResult {
    /// The name of the document.
    pub source_name: Option<String>,
    /// The address of the document.
    pub source_link: Option<String>,
    /// The text.
    pub text: String,
    /// The result as the program has it, for an own [format](TextSearch::format).
    pub raw: Raw,
}

impl TextSearchResult {
    /// Only a text.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Sets the name of the document.
    #[must_use]
    pub fn source_name(mut self, name: impl Into<String>) -> Self {
        self.source_name = Some(name.into());
        self
    }

    /// Sets the address of the document.
    #[must_use]
    pub fn source_link(mut self, link: impl Into<String>) -> Self {
        self.source_link = Some(link.into());
        self
    }

    /// Sets the result as the program has it.
    #[must_use]
    pub fn raw(mut self, raw: Raw) -> Self {
        self.raw = raw;
        self
    }
}

/// Gives the model texts that a function of the program finds: before each run, or when the model asks.
///
/// When the function fails, the run goes on without the texts, and the log has the error.
///
/// ```
/// use agent_framework_vectors::providers::{TextSearch, TextSearchResult};
///
/// let search = TextSearch::new(|question: String| async move {
///     Ok(vec![TextSearchResult::new(format!("Nothing about {question}")).source_name("Manual")])
/// })
/// .recent_messages(4);
/// ```
#[derive(Clone)]
pub struct TextSearch {
    id: String,
    search: SearchText,
    /// The name and the description of the tool. `None`: the provider searches before each run.
    tool: Option<(String, String)>,
    prompt: String,
    citations: String,
    format: Option<Format>,
    recent_limit: usize,
    recent_roles: Vec<Role>,
    log_data: LogData,
    search_filter: Option<MessageFilter>,
    input_filter: Option<MessageFilter>,
    answer_filter: Option<MessageFilter>,
}

/// What the session keeps, in the form of the .NET version.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Recent {
    #[serde(default, rename = "recentMessagesText")]
    texts: Vec<String>,
}

impl fmt::Debug for TextSearch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextSearch")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl TextSearch {
    /// Searches with this function before each run. It gets the texts of the request, one line for each message.
    pub fn new<F, B>(search: F) -> Self
    where
        F: Fn(String) -> B + Send + Sync + 'static,
        B: Future<Output = Result<Vec<TextSearchResult>>> + Send + 'static,
    {
        Self {
            id: "TextSearchProvider".to_owned(),
            search: Arc::new(move |question| Box::pin(search(question))),
            tool: None,
            prompt: PROMPT.to_owned(),
            citations: CITATIONS.to_owned(),
            format: None,
            recent_limit: 0,
            recent_roles: vec![Role::USER],
            log_data: LogData::Hidden,
            search_filter: None,
            input_filter: None,
            answer_filter: None,
        }
    }

    /// Sets the id of the provider. The session keeps the last messages under it.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Gives the model the tool `Search`, and does not search before a run.
    #[must_use]
    pub fn on_demand(self) -> Self {
        self.tool(
            "Search",
            "Allows searching for additional information to help answer the user question.",
        )
    }

    /// The same as [`on_demand`](Self::on_demand), with an own name and description.
    #[must_use]
    pub fn tool(mut self, name: impl Into<String>, description: impl Into<String>) -> Self {
        self.tool = Some((name.into(), description.into()));
        self
    }

    /// Sets the text before the results.
    #[must_use]
    pub fn prompt(mut self, text: impl Into<String>) -> Self {
        self.prompt = text.into();
        self
    }

    /// Sets the text after the results, about citations.
    #[must_use]
    pub fn citations(mut self, text: impl Into<String>) -> Self {
        self.citations = text.into();
        self
    }

    /// Sets how the results become one text. Then the two texts around them have no effect.
    #[must_use]
    pub fn format(
        mut self,
        format: impl Fn(&[TextSearchResult]) -> String + Send + Sync + 'static,
    ) -> Self {
        self.format = Some(Arc::new(format));
        self
    }

    /// Searches also with the last messages of the session, at most this number. So a short question keeps its meaning. Without it: 0.
    #[must_use]
    pub fn recent_messages(mut self, limit: usize) -> Self {
        self.recent_limit = limit;
        self
    }

    /// Sets whose last messages count. Without it: only the ones of the person.
    #[must_use]
    pub fn recent_roles(mut self, roles: impl Into<Vec<Role>>) -> Self {
        self.recent_roles = roles.into();
        self
    }

    /// Sets if the log can have the texts.
    #[must_use]
    pub fn log_data(mut self, data: LogData) -> Self {
        self.log_data = data;
        self
    }

    /// Sets which messages make the question. The function sees the messages of the providers before this one too.
    #[must_use]
    pub fn search_filter(
        mut self,
        filter: impl Fn(&Message) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.search_filter = Some(Arc::new(filter));
        self
    }

    /// Sets which messages of the request count as last messages. The function sees the messages of the other providers too.
    #[must_use]
    pub fn input_filter(
        mut self,
        filter: impl Fn(&Message) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.input_filter = Some(Arc::new(filter));
        self
    }

    /// Sets which messages of the answer count as last messages.
    #[must_use]
    pub fn answer_filter(
        mut self,
        filter: impl Fn(&Message) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.answer_filter = Some(Arc::new(filter));
        self
    }

    /// Searches, and gives the text for the model. It is empty without results.
    ///
    /// # Errors
    ///
    /// The function of the program failed.
    pub async fn search(&self, question: &str) -> Result<String> {
        let results = (self.search)(question.to_owned()).await?;
        info!(count = results.len(), "The text search has results.");
        let answer = self.write(&results);
        if enabled!(Level::TRACE) {
            let (input, output) = (self.log_data.show(question), self.log_data.show(&answer));
            // Safe in a log: the setting `log_data` allows `input` and `output`.
            trace!(%input, %output, "The text search gives this text.");
        }
        Ok(answer)
    }

    fn write(&self, results: &[TextSearchResult]) -> String {
        if results.is_empty() {
            return String::new();
        }
        if let Some(format) = &self.format {
            return format(results);
        }
        let mut lines = vec![self.prompt.clone()];
        for result in results {
            let named = [
                ("SourceDocName", &result.source_name),
                ("SourceDocLink", &result.source_link),
            ];
            for (name, value) in named {
                if let Some(value) = value.as_deref().filter(|value| !value.trim().is_empty()) {
                    lines.push(format!("{name}: {value}"));
                }
            }
            lines.push(format!("Contents: {}", result.text));
            lines.push("----".to_owned());
        }
        lines.push(self.citations.clone());
        lines.push(String::new());
        lines.join("\n")
    }

    fn make_tool(&self, name: &str, description: &str) -> Tool {
        let search = self.clone();
        let run = move |arguments: JsonMap, _: ToolContext| {
            let search = search.clone();
            async move {
                let question = question_of(&arguments)?;
                search.search(question).await.map_err(ToolError::from)
            }
        };
        let tool = Tool::with_schema(name, description, question_schema(), run);
        tool.with_property("context_source", self.id.as_str())
    }

    /// The texts of the last messages of the session.
    fn recent(&self, turn: &Turn) -> Result<Vec<String>> {
        if self.recent_limit == 0 {
            return Ok(Vec::new());
        }
        let recent: Option<Recent> = turn.session.get(&self.id)?;
        Ok(recent.unwrap_or_default().texts)
    }
}

/// The schema of a tool with one question.
pub(super) fn question_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"userQuestion": {"type": "string"}},
        "required": ["userQuestion"],
        "additionalProperties": false,
    })
}

pub(super) fn question_of(arguments: &JsonMap) -> Result<&str, ToolError> {
    let question = arguments.get("userQuestion").and_then(Value::as_str);
    question.ok_or_else(|| {
        ArgumentError::new(
            "userQuestion",
            "must be a text",
            "The question must be a text.",
        )
        .into()
    })
}

impl ContextProvider for TextSearch {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if let Some((name, description)) = &self.tool {
                turn.add_tool(self.make_tool(name, description));
                return Ok(());
            }
            let mut texts = self.recent(turn)?;
            let messages = chosen(self.search_filter.as_ref(), turn.context(), &turn.input);
            texts.extend(messages.into_iter().filter_map(text_of));
            match self.search(&texts.join("\n")).await {
                Ok(text) if text.is_empty() => {}
                Ok(text) => turn.add_messages(&self.id, [Message::user(text)]),
                Err(error) => {
                    let error = Telemetry::of(&turn.values).log_text(&error);
                    // Safe in a log: `error` asks the switch for private data.
                    error!(%error, "The text search failed.");
                }
            }
            Ok(())
        })
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if self.recent_limit == 0 {
                return Ok(());
            }
            let input = chosen(self.input_filter.as_ref(), &turn.context, &turn.input);
            let filter = self.answer_filter.as_ref();
            let is_chosen = |message: &&Message| filter.is_none_or(|filter| filter(message));
            let answers = turn.answer.messages.iter().filter(is_chosen);
            let has_role = |message: &&Message| self.recent_roles.contains(&message.role);
            let texts = input
                .into_iter()
                .chain(answers)
                .filter(has_role)
                .filter_map(text_of);
            turn.session.update(&self.id, |recent: &mut Recent| {
                recent.texts.extend(texts);
                let too_many = recent.texts.len().saturating_sub(self.recent_limit);
                recent.texts.drain(..too_many);
            })
        })
    }
}
