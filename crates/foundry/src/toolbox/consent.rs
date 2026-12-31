//! Reads the failure of a toolbox that needs a sign-in of the person.

use std::fmt;

use agent_framework_core::types::{
    ConsentRequest, Content, ContentKind, Error, ErrorKind, JsonMap,
};
use agent_framework_mcp::McpError;
use serde::Deserialize;
use serde_json::Value;

use super::ConsentOrigins;

const REQUIRED: &str = "CONSENT_REQUIRED";
/// The types of a source whose link is for a person.
const SOURCES: [&str; 2] = ["mcp", "a2a_preview"];
/// The code of JSON-RPC for a call that needs a consent.
const NEEDS_CONSENT: i64 = -32006;
/// The most letters of a name in an error or a log.
const LONGEST_NAME: usize = 128;

/// A tool of a toolbox needs a consent of the person. `Debug` does not show the link, and it shows the source only when that is a plain name.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConsentNeed {
    /// The tool or the server that needs it.
    pub source: String,
    /// The page for this person. It can have a code that works one time, so do not write it into a log.
    pub link: String,
}

impl ConsentNeed {
    /// A consent that a tool of this source needs.
    #[must_use]
    pub fn new(source: impl Into<String>, link: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            link: link.into(),
        }
    }
}

impl fmt::Debug for ConsentNeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConsentNeed")
            .field("source", &plain(Some(&self.source)))
            .finish_non_exhaustive()
    }
}

/// The cause of an error of a toolbox that a person can remove with a consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentNeeded {
    toolbox: String,
    needs: Vec<ConsentNeed>,
}

impl ConsentNeeded {
    /// Finds it in the causes of an error.
    #[must_use]
    pub fn of(error: &Error) -> Option<&Self> {
        error.downcast_ref()
    }

    /// The name of the toolbox.
    #[must_use]
    pub fn toolbox(&self) -> &str {
        &self.toolbox
    }

    /// What the person must do. There is one entry or more.
    #[must_use]
    pub fn needs(&self) -> &[ConsentNeed] {
        &self.needs
    }

    /// The requests for the person. A run pauses with them.
    #[must_use]
    pub fn contents(&self) -> Vec<Content> {
        self.needs.iter().map(content).collect()
    }
}

impl fmt::Display for ConsentNeeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the toolbox '{}' needs a consent first", self.toolbox)
    }
}

impl std::error::Error for ConsentNeeded {}

fn content(need: &ConsentNeed) -> Content {
    let mut content = Content::from(ConsentRequest {
        id: None,
        consent_link: need.link.clone(),
    });
    let label = JsonMap::from_iter([("server_label".to_owned(), need.source.as_str().into())]);
    // The same places as in a request for a consent of the model service.
    let mut both = label.clone();
    both.insert("openai".to_owned(), label.into());
    content.additional_properties = both;
    content
}

/// The requests for the person when an error is only about consents, for example of a toolbox or of a tool. `None`: the error is about
/// something else.
#[must_use]
pub fn consent_requests(error: &Error) -> Option<Vec<Content>> {
    if let Some(needed) = ConsentNeeded::of(error) {
        return Some(needed.contents());
    }
    if error.kind() != ErrorKind::UserInputRequired {
        return None;
    }
    let contents = error.detail::<Vec<Content>>()?;
    let is_consent = |content: &Content| matches!(content.kind, ContentKind::ConsentRequest(_));
    let is_only_consent = !contents.is_empty() && contents.iter().all(is_consent);
    is_only_consent.then(|| contents.clone())
}

/// The error for a failure of the toolbox that is about a consent. Its text and its causes never have a link.
///
/// It is a [`ConsentNeeded`] only when each source failed for a consent and each link can be shown: else the tool still fails after the
/// person gave the consent.
pub(super) fn explain(toolbox: &str, origins: &ConsentOrigins, error: &McpError) -> Option<Error> {
    let McpError::Rpc {
        code,
        message,
        data,
    } = error
    else {
        return None;
    };
    let is_in_data = || {
        let data = data.as_ref();
        data.is_some_and(|data| data.to_string().contains(REQUIRED))
    };
    if *code != NEEDS_CONSENT && !message.contains(REQUIRED) && !is_in_data() {
        return None;
    }
    let failures = read(message);
    let needs = failures.as_deref().and_then(|all| needs(toolbox, all));
    let shown = needs.filter(|needs| {
        let is_allowed = needs.iter().all(|need| origins.allows(&need.link));
        if !is_allowed {
            // Safe in a log: `toolbox` is a name of the program.
            tracing::warn!(
                toolbox,
                "a consent is left out, because the place of its link is not allowed"
            );
        }
        is_allowed
    });
    let Some(needs) = shown else {
        let sources = failures.as_deref().map(describe);
        let sources = sources.unwrap_or_else(|| "unreadable".to_owned());
        // Safe in a log: `toolbox` is a name of the program, and `sources` has only names and codes in plain letters.
        tracing::warn!(
            toolbox,
            sources,
            "a toolbox failed, and a consent alone does not help"
        );
        let text = format!(
            "The toolbox '{toolbox}' failed, and the program cannot ask for a consent. Failed tool sources: {sources}."
        );
        return Some(Error::new(ErrorKind::ToolExecution, text));
    };
    let cause = ConsentNeeded {
        toolbox: toolbox.to_owned(),
        needs,
    };
    let contents = cause.contents();
    let error = Error::new(
        ErrorKind::UserInputRequired,
        format!("The toolbox '{toolbox}' requires OAuth consent."),
    );
    Some(error.with_detail(contents).with_source(cause))
}

/// One source of tools that failed.
#[derive(Deserialize)]
struct Failure {
    name: Option<Value>,
    #[serde(rename = "type")]
    kind: Option<Value>,
    error: Option<Cause>,
}

#[derive(Deserialize)]
struct Cause {
    code: Option<String>,
    message: Option<String>,
}

/// The JSON after the text of the failure. `None`: it has another form.
fn read(message: &str) -> Option<Vec<Failure>> {
    #[derive(Deserialize)]
    struct All {
        errors: Vec<Failure>,
    }
    let start = message.find('{')?;
    let all: All = serde_json::from_str(message.get(start..)?).ok()?;
    (!all.errors.is_empty()).then_some(all.errors)
}

/// `None`: a source failed for another reason, or it has no name or no link that can be read.
fn needs(toolbox: &str, failures: &[Failure]) -> Option<Vec<ConsentNeed>> {
    let need = |failure: &Failure| {
        let cause = failure.error.as_ref()?;
        let link = cause.message.as_ref().filter(|link| !link.is_empty())?;
        let kind = failure.kind.as_ref();
        let is_known = kind.is_none_or(|kind| SOURCES.iter().any(|known| kind == known));
        if !is_known || cause.code.as_deref() != Some(REQUIRED) {
            return None;
        }
        let source = match &failure.name {
            None => toolbox,
            Some(Value::String(name)) if !name.is_empty() => name,
            Some(_) => return None,
        };
        Some(ConsentNeed {
            source: source.to_owned(),
            link: link.clone(),
        })
    };
    failures.iter().map(need).collect()
}

/// A text of the toolbox for an error or a log. The toolbox can write a link in each place, so only a plain name is shown.
fn plain(text: Option<&str>) -> &str {
    let is_plain =
        |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '_' | '-' | '.');
    let text = text.filter(|text| {
        !text.is_empty() && text.len() <= LONGEST_NAME && text.chars().all(is_plain)
    });
    text.unwrap_or("unknown")
}

/// The names and codes of the sources.
fn describe(failures: &[Failure]) -> String {
    let lines = failures.iter().map(|failure| {
        let name = failure.name.as_ref().and_then(Value::as_str);
        let code = failure
            .error
            .as_ref()
            .and_then(|cause| cause.code.as_deref());
        format!("{} ({})", plain(name), plain(code))
    });
    lines.collect::<Vec<_>>().join(", ")
}
