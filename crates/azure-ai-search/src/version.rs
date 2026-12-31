//! Which version of the interface a program uses, and what that version has.

use std::fmt;
use std::str::FromStr;

use agent_framework_types::{Error, ErrorKind, Result};

/// The version when the program chooses none. It is a stable one.
const STABLE: &str = "2026-04-01";
const PREVIEW: &str = "-preview";

/// A version of the interface of the service: a date, with `-preview` for one that Microsoft can still change.
///
/// Some functions exist only in a preview version. To choose one is the consent of the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiVersion {
    text: String,
    date_length: usize,
}

impl Default for ApiVersion {
    fn default() -> Self {
        Self {
            text: STABLE.to_owned(),
            date_length: STABLE.len(),
        }
    }
}

impl fmt::Display for ApiVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl FromStr for ApiVersion {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let date = text.strip_suffix(PREVIEW).unwrap_or(text);
        let is_date = date.len() == 10
            && date.bytes().enumerate().all(|(index, letter)| match index {
                4 | 7 => letter == b'-',
                _ => letter.is_ascii_digit(),
            });
        if !is_date {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "An API version of Azure AI Search is a date such as 2026-04-01, with -preview for a preview version.",
            ));
        }
        Ok(Self {
            text: text.to_owned(),
            date_length: date.len(),
        })
    }
}

/// Something that only a preview version has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preview {
    VectorThreshold,
    HybridSearch,
    StrictPostFilter,
    QueryIdentity,
    PermissionSchema,
    IndexListing,
    AnswerSynthesis,
    RetrievalEffort,
}

impl Preview {
    /// The name and the first version with the form that this crate knows.
    fn facts(self) -> (&'static str, &'static str) {
        match self {
            Self::VectorThreshold => ("vector_threshold", "2026-05-01"),
            Self::HybridSearch => ("hybrid_search", "2026-05-01"),
            Self::StrictPostFilter => ("strict_post_filter", "2026-05-01"),
            Self::QueryIdentity => ("query_identity", "2026-05-01"),
            Self::PermissionSchema => ("permission_schema", "2026-08-01"),
            Self::IndexListing => ("index_listing", "2026-08-01"),
            Self::AnswerSynthesis => ("answer_synthesis", "2026-05-01"),
            Self::RetrievalEffort => ("retrieval_reasoning_effort", "2026-05-01"),
        }
    }
}

impl ApiVersion {
    /// True for a version that Microsoft can still change.
    #[must_use]
    pub fn is_preview(&self) -> bool {
        self.text.len() > self.date_length
    }

    /// True when this version has a function.
    pub(crate) fn has(&self, preview: Preview) -> bool {
        let (_, first) = preview.facts();
        // Dates in this form have the order of the calendar.
        self.is_preview() && self.text.get(..self.date_length) >= Some(first)
    }

    /// Checks that this version has a function. The crate never changes the version by itself.
    pub(crate) fn require(&self, preview: Preview) -> Result<()> {
        if self.has(preview) {
            return Ok(());
        }
        let (name, first) = preview.facts();
        Err(Error::new(
            ErrorKind::Unsupported,
            format!(
                "'{name}' needs the API version {first}{PREVIEW} or a newer preview version; the connection uses {self}."
            ),
        ))
    }
}
