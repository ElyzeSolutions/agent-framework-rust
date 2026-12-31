//! Where a streamed text belongs.

use serde::{Deserialize, Serialize};

/// The place of a streamed text. A reader that shows text live sees with it where one text ends and the next one starts.
///
/// The joined answer does not have it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TextPlace {
    /// The number of the model call in the run: 1, 2, 3 ... A client does not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_call: Option<u32>,
    /// The id of the item at the provider.
    pub item_id: String,
    /// The number of the part in its item, from 0.
    pub part: u32,
    /// Whether more text can come for this part.
    pub state: TextState,
}

/// Whether more text can come.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextState {
    /// More can come.
    #[default]
    Open,
    /// This was the end. The update with it can have no text.
    Done,
}

impl TextPlace {
    /// The place of a text that is still open.
    pub fn new(item_id: impl Into<String>, part: u32) -> Self {
        Self {
            item_id: item_id.into(),
            part,
            ..Self::default()
        }
    }

    /// The same place at its end.
    #[must_use]
    pub fn done(mut self) -> Self {
        self.state = TextState::Done;
        self
    }
}
