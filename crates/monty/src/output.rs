//! What the code prints.

use std::sync::{Arc, Mutex, PoisonError};

/// Takes the printed text, up to a limit. A copy writes to the same place.
#[derive(Debug, Clone)]
pub struct Output(Arc<Mutex<Printed>>);

#[derive(Debug)]
struct Printed {
    text: String,
    left: usize,
    is_cut: bool,
}

impl Output {
    /// Keeps this many letters.
    #[must_use]
    pub fn new(letters: usize) -> Self {
        Self(Arc::new(Mutex::new(Printed {
            text: String::new(),
            left: letters,
            is_cut: false,
        })))
    }

    /// Adds a text. What is over the limit is lost.
    pub fn write(&self, text: &str) {
        let mut printed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if printed.is_cut {
            return;
        }
        let end = text
            .char_indices()
            .nth(printed.left)
            .map(|(place, _)| place);
        let (kept, _) = text.split_at(end.unwrap_or(text.len()));
        printed.left -= kept.chars().count();
        printed.is_cut = end.is_some();
        printed.text.push_str(kept);
    }

    /// The text so far, and whether its end is missing.
    #[must_use]
    pub fn read(&self) -> (String, bool) {
        let printed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        (printed.text.clone(), printed.is_cut)
    }
}
