//! Instructions for the model.

use serde_json::Value;

/// Instructions for the model: a text, or parts in the form of one service.
#[derive(Debug, Clone, PartialEq)]
pub enum Instructions {
    /// A text.
    Text(String),
    /// Parts in the form of one service, for example with marks for its cache.
    Parts(Vec<Value>),
}

impl Instructions {
    /// True without any instruction.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::Parts(parts) => parts.is_empty(),
        }
    }

    /// Adds instructions after these ones, so the start of the request stays the same for the cache of the service.
    ///
    /// Two texts get a line break between them. Parts stay parts: a text goes in as one part.
    #[must_use]
    pub fn join(self, more: Self) -> Self {
        if self.is_empty() {
            return more;
        }
        if more.is_empty() {
            return self;
        }
        match (self, more) {
            (Self::Text(base), Self::Text(more)) => Self::Text(format!("{base}\n{more}")),
            (base, more) => {
                let mut parts = base.into_parts();
                parts.extend(more.into_parts());
                Self::Parts(parts)
            }
        }
    }

    fn into_parts(self) -> Vec<Value> {
        match self {
            Self::Text(text) => vec![Value::String(text)],
            Self::Parts(parts) => parts,
        }
    }
}

impl From<&str> for Instructions {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Instructions {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}
