//! Finds the JSON in the text of a model.

use std::collections::BTreeSet;

use serde_json::Value;

const FENCE: &str = "```";

/// How often each byte of a text can be read as JSON, for each of the two searches.
const READS: usize = 2;

/// The JSON of an answer: the whole text, or the last good block between fences, or the last object or array in the text.
///
/// The work grows with the length of the text and not faster, also for a text that was made to be hard.
pub(crate) fn json_of(text: &str) -> Option<Value> {
    let text = text.trim();
    if let Ok(value) = serde_json::from_str(text) {
        return Some(value);
    }
    let last = |blocks: Vec<&str>| {
        let mut blocks = blocks.into_iter().rev();
        blocks.find_map(|block| serde_json::from_str(block).ok())
    };
    last(blocks(text, true))
        .or_else(|| last(blocks(text, false)))
        .or_else(|| last_in(text))
}

/// The texts between fences. With `json_only`, the word `json` must be after the first fence.
fn blocks(text: &str, json_only: bool) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some((_, after)) = rest.split_once(FENCE) {
        let content = if json_only {
            after_json(after)
        } else {
            Some(after)
        };
        let Some(content) = content else {
            rest = after;
            continue;
        };
        let Some((block, next)) = content.trim_start().split_once(FENCE) else {
            break;
        };
        found.push(block.trim());
        rest = next;
    }
    found
}

/// The text after the word `json`, but not after a word that only starts with it.
fn after_json(text: &str) -> Option<&str> {
    let after = text.strip_prefix("json")?;
    let ends = |next: char| next.is_whitespace() || matches!(next, '{' | '[');
    let is_word = after.starts_with(ends) || after.is_empty() || after.starts_with(FENCE);
    is_word.then_some(after)
}

/// The first and the last byte of a possible object or array.
type Range = (usize, usize);

/// Pairs the brackets of a text, forward or backward. Quotes count only inside of brackets. A quote after an odd number of `\` is a
/// part of a string.
fn pairs(text: &str, is_forward: bool, found: &mut BTreeSet<Range>) {
    let bytes = text.as_bytes();
    let escaped = escaped_quotes(bytes);
    let mut objects: Vec<usize> = Vec::new();
    let mut arrays: Vec<usize> = Vec::new();
    let mut in_string = false;
    let mut see = |place: usize, byte: u8| {
        let (opens, closes) = match (byte, is_forward) {
            (b'{', true) | (b'}', false) => (Some(&mut objects), None),
            (b'[', true) | (b']', false) => (Some(&mut arrays), None),
            (b'}', true) | (b'{', false) => (None, Some(&mut objects)),
            (b']', true) | (b'[', false) => (None, Some(&mut arrays)),
            (b'"', _) => {
                let is_open = !objects.is_empty() || !arrays.is_empty();
                if is_open && !escaped.contains(&place) {
                    in_string = !in_string;
                }
                return;
            }
            _ => return,
        };
        if in_string {
            return;
        }
        if let Some(opens) = opens {
            opens.push(place);
        } else if let Some(start) = closes.and_then(Vec::pop) {
            found.insert(if is_forward {
                (start, place)
            } else {
                (place, start)
            });
        }
    };
    let all = bytes.iter().copied().enumerate();
    if is_forward {
        all.for_each(|(place, byte)| see(place, byte));
    } else {
        all.rev().for_each(|(place, byte)| see(place, byte));
    }
}

fn escaped_quotes(bytes: &[u8]) -> BTreeSet<usize> {
    let mut quotes = BTreeSet::new();
    let mut is_escaped = false;
    for (place, byte) in bytes.iter().enumerate() {
        match byte {
            b'\\' => is_escaped = !is_escaped,
            b'"' if is_escaped => {
                quotes.insert(place);
                is_escaped = false;
            }
            _ => is_escaped = false,
        }
    }
    quotes
}

/// The last object or array in a text. An outer one wins over the ones in it.
fn last_in(text: &str) -> Option<Value> {
    let mut found = BTreeSet::new();
    pairs(text, true, &mut found);
    pairs(text, false, &mut found);
    // Ranges that touch each other belong together: at most one JSON comes from each group.
    let mut groups: Vec<(usize, Vec<Range>)> = Vec::new();
    for range in found {
        match groups.last_mut() {
            Some((end, group)) if range.0 <= *end => {
                *end = range.1.max(*end);
                group.push(range);
            }
            _ => groups.push((range.1, vec![range])),
        }
    }
    let mut groups = groups.iter().rev();
    groups.find_map(|(end, group)| in_group(text, *end, group))
}

/// Reads ranges as JSON until its budget is used up.
struct Reader<'t> {
    text: &'t str,
    budget: usize,
}

impl Reader<'_> {
    /// Pays for a range. False: the budget is too small for it.
    fn pays(&mut self, (start, end): Range) -> bool {
        let length = end.saturating_sub(start).saturating_add(1);
        let left = self.budget.checked_sub(length);
        self.budget = left.unwrap_or(self.budget);
        left.is_some()
    }

    fn read(&self, (start, end): Range) -> Option<Value> {
        serde_json::from_str(self.text.get(start..=end)?).ok()
    }
}

fn in_group(text: &str, end: usize, group: &[Range]) -> Option<Value> {
    let start = group.first()?.0;
    let budget = end
        .saturating_sub(start)
        .saturating_add(1)
        .saturating_mul(READS);
    // First from the left, the outer one before the ones in it. After a good one the next one starts behind it.
    let mut reader = Reader { text, budget };
    let mut last = None;
    let mut behind = 0;
    let mut tried = BTreeSet::new();
    for range in group {
        if reader.budget == 0 {
            break;
        }
        if range.0 < behind {
            continue;
        }
        if !reader.pays(*range) {
            continue;
        }
        tried.insert(*range);
        if let Some(value) = reader.read(*range) {
            last = Some(value);
            behind = range.1.saturating_add(1);
        }
    }
    // Then the small ones behind it, which a broken bracket can hide.
    let mut rest: Vec<Range> = group.to_vec();
    rest.retain(|range| range.0 >= behind && !tried.contains(range));
    rest.sort_by_key(|range| (range.1.saturating_sub(range.0), std::cmp::Reverse(range.0)));
    let mut reader = Reader { text, budget };
    let mut better: Option<(Range, Value)> = None;
    for range in rest {
        if reader.budget == 0 {
            break;
        }
        let is_paid = reader.pays(range);
        let Some(value) = is_paid.then(|| reader.read(range)).flatten() else {
            continue;
        };
        let wins = better.as_ref().is_none_or(|(best, _)| {
            let is_around = range.0 <= best.0 && range.1 >= best.1;
            let is_inside = best.0 <= range.0 && best.1 >= range.1;
            is_around || (!is_inside && range.0 > best.0)
        });
        if wins {
            better = Some((range, value));
        }
    }
    better.map(|(_, value)| value).or(last)
}
