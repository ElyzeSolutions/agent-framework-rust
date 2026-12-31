//! Which tools need the yes of a person.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;

use crate::RemoteTool;

type Decide = Arc<dyn Fn(&RemoteTool) -> Result<bool> + Send + Sync>;

/// Which tools and prompts of a server need the yes of a person before each call.
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum ApprovalRule {
    /// None.
    #[default]
    Never,
    /// All.
    Always,
    /// It depends on the name.
    Lists(ApprovalLists),
    /// The program decides for each one, also again when the server changes its list. `true`: a person must say yes.
    ///
    /// A tool that runs without a yes is checked again before each call, with the newest list. When the list did not load, or the
    /// tool needs a yes now, the call is an error.
    Decide(Decide),
}

impl ApprovalRule {
    /// Decides with a function. `true`: a person must say yes.
    pub fn decide(decide: impl Fn(&RemoteTool) -> bool + Send + Sync + 'static) -> Self {
        Self::try_decide(move |tool| Ok(decide(tool)))
    }

    /// Decides with a function that can fail, for example because the server describes its rule in a wrong way. After an error the
    /// whole list does not load.
    pub fn try_decide(
        decide: impl Fn(&RemoteTool) -> Result<bool> + Send + Sync + 'static,
    ) -> Self {
        Self::Decide(Arc::new(decide))
    }

    pub(crate) fn is_needed(&self, tool: &RemoteTool) -> Result<bool> {
        Ok(match self {
            Self::Never => false,
            Self::Always => true,
            Self::Lists(lists) => {
                if tool.names.is_in(&lists.always) {
                    true
                } else if tool.names.is_in(&lists.never) {
                    false
                } else {
                    lists.default == Some(true)
                }
            }
            Self::Decide(decide) => return decide(tool),
        })
    }

    /// All names in the lists.
    pub(crate) fn configured_names(&self) -> impl Iterator<Item = &str> {
        let lists = match self {
            Self::Lists(lists) => Some(lists),
            _ => None,
        };
        lists
            .into_iter()
            .flat_map(|lists| lists.always.iter().chain(&lists.never))
            .map(String::as_str)
    }

    /// A question that the settings leave open.
    pub(crate) fn warning(&self) -> Option<&'static str> {
        match self {
            Self::Lists(lists) if lists.has_never && lists.default.is_none() => Some(
                "The approval lists name tools that never need approval, and have no default. A tool in neither list runs \
                 without approval. Set a default to make this choice clear.",
            ),
            _ => None,
        }
    }
}

impl fmt::Debug for ApprovalRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Never => f.write_str("Never"),
            Self::Always => f.write_str("Always"),
            Self::Lists(lists) => lists.fmt(f),
            Self::Decide(_) => f.write_str("Decide(..)"),
        }
    }
}

impl From<ApprovalLists> for ApprovalRule {
    fn from(lists: ApprovalLists) -> Self {
        Self::Lists(lists)
    }
}

/// Names of tools that always or never need an approval. `always` wins over `never`, and `never` over the default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApprovalLists {
    always: BTreeSet<String>,
    never: BTreeSet<String>,
    /// The program gave the list `never`, also when it is empty.
    has_never: bool,
    default: Option<bool>,
}

impl ApprovalLists {
    /// Empty lists. No tool needs an approval.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// These tools need an approval.
    #[must_use]
    pub fn always<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        self.always.extend(names.into_iter().map(Into::into));
        self
    }

    /// These tools need none.
    #[must_use]
    pub fn never<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        self.has_never = true;
        self.never.extend(names.into_iter().map(Into::into));
        self
    }

    /// What holds for a tool that is in no list. `true`: it needs an approval. Prefer that: a server can add tools at any time.
    #[must_use]
    pub const fn default_needs_approval(mut self, needs_approval: bool) -> Self {
        self.default = Some(needs_approval);
        self
    }
}
