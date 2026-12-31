//! A compaction that writes down what it sees.

use std::sync::{Arc, Mutex};

use agent_framework_compaction::CompactionProvider;
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, CompactionStrategy, transcript::MessageList};

/// The texts of each call. It can hide the messages with one text, or all.
#[derive(Clone, Default)]
pub struct Watch {
    pub seen: Arc<Mutex<Vec<Vec<String>>>>,
    pub hides: Option<&'static str>,
    pub hides_all: bool,
}

impl Watch {
    pub fn seen(&self) -> Vec<Vec<String>> {
        self.seen.lock().unwrap().clone()
    }

    /// It works on the stored history after a run.
    pub fn after(&self) -> CompactionProvider {
        CompactionProvider::new().with_after(Arc::new(self.clone()))
    }
}

impl CompactionStrategy for Watch {
    fn name(&self) -> &'static str {
        "watch"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let texts = messages.visible().map(Message::text);
        self.seen.lock().unwrap().push(texts.collect());
        let mut is_changed = false;
        for entry in messages.entries_mut() {
            let is_named = self.hides.is_some_and(|text| entry.message.text() == text);
            if self.hides_all || is_named {
                entry.marks.exclude("test");
                is_changed = true;
            }
        }
        Box::pin(std::future::ready(Ok(is_changed)))
    }
}
