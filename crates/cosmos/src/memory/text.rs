//! How memories look for the model.

use std::fmt::Write;

use super::client::Memory;

/// One line for each memory: `[fact] Likes tea (confidence: 0.95)`, or only the text when its kind or its confidence is not known.
#[must_use]
pub fn format_memories(memories: &[Memory]) -> String {
    let mut out = String::new();
    for (index, memory) in memories.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        // Writing to a text never fails.
        let _ = match (&memory.kind, memory.confidence) {
            (Some(kind), Some(confidence)) => {
                write!(
                    out,
                    "[{kind}] {} (confidence: {confidence:.2})",
                    memory.content
                )
            }
            _ => write!(out, "{}", memory.content),
        };
    }
    out
}
