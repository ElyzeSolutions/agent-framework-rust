//! Chooses what a model reads to write a summary.

use agent_framework_core::transcript::Tokenizer;
use agent_framework_core::types::Message;

use crate::summary_text::message_lines;

/// The messages for one summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SummaryInput {
    /// The places of the chosen groups.
    pub groups: Vec<usize>,
    /// The text of their messages, one line for each one.
    pub text: String,
}

/// Takes whole groups, the oldest first, while the prompt and the text fit into `limit` tokens.
///
/// A first group that is too large is left out. After it, the choice stops at the first group that does not fit. The text of a group
/// is counted one time only.
#[must_use]
pub fn select_summary_input(
    groups: &[Vec<&Message>],
    prompt: &str,
    limit: Option<u64>,
    tokenizer: &dyn Tokenizer,
) -> SummaryInput {
    let mut input = SummaryInput::default();
    let mut number = 1;
    let base = limit.map(|limit| (limit, tokenizer.count(prompt), tokenizer.count("\n")));
    let mut used = 0;
    for (index, messages) in groups.iter().enumerate() {
        let text = message_lines(number, messages.iter().copied());
        let is_first = input.groups.is_empty();
        if let Some((limit, prompt, line_break)) = base {
            let more = if is_first { 0 } else { line_break };
            let next = used + tokenizer.count(&text) + more;
            if prompt + next > limit {
                if is_first {
                    continue;
                }
                break;
            }
            used = next;
        }
        if !is_first {
            input.text.push('\n');
        }
        input.text.push_str(&text);
        input.groups.push(index);
        number += messages.len();
    }
    input
}
