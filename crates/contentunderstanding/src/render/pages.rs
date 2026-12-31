//! Shows the model where each page starts, so that it can name the page of a fact.

use std::ops::Range;

use serde_json::Number;

use super::is_document;
use crate::result::{AnalyzedContent, Plain};

/// The start of the mark of a page. A newer service writes the same marks itself.
const MARK: &str = "<!-- InputPageNumber:";
const PAGE_BREAK: &str = "<!-- PageBreak -->";

/// The page of a document as a number, or its pages as `2-3, 5`.
pub(super) fn numbers(content: &AnalyzedContent) -> Option<Plain> {
    if !is_document(content) {
        return None;
    }
    let mut pages: Vec<u64> = content
        .pages
        .iter()
        .filter_map(|page| page.page_number)
        .collect();
    pages.sort_unstable();
    pages.dedup();
    let mut ranges: Vec<Range<u64>> = Vec::new();
    for page in pages {
        match ranges.last_mut() {
            Some(last) if last.end == page => last.end = page.saturating_add(1),
            _ => ranges.push(page..page.saturating_add(1)),
        }
    }
    if ranges.is_empty() {
        let (start, end) = (content.start_page_number?, content.end_page_number?);
        ranges.push(start..end.saturating_add(1));
    }
    let last = |range: &Range<u64>| range.end.saturating_sub(1);
    if let [only] = ranges.as_slice()
        && only.start == last(only)
    {
        return Some(Plain::Number(Number::from(only.start)));
    }
    let texts = ranges.iter().map(|range| {
        if range.start == last(range) {
            range.start.to_string()
        } else {
            format!("{}-{}", range.start, last(range))
        }
    });
    Some(Plain::Text(texts.collect::<Vec<_>>().join(", ")))
}

/// Writes a mark at the start of each page.
pub(super) fn with_marks(content: &AnalyzedContent, markdown: &str) -> String {
    if markdown.contains(MARK) {
        return markdown.to_owned();
    }
    let starts = content.pages.iter().filter_map(|page| {
        let start = page.spans.first()?.offset;
        Some((start, page.page_number?))
    });
    let mut starts: Vec<_> = starts.collect();
    if starts.is_empty() {
        return at_breaks(markdown, content.start_page_number.unwrap_or(1));
    }
    starts.sort_by_key(|(start, _)| *start);
    at_starts(markdown, &starts)
}

/// The service said where each page starts. The marks take the place of the page breaks in the text.
fn at_starts(markdown: &str, starts: &[(usize, u64)]) -> String {
    let characters: Vec<_> = starts.iter().map(|(start, _)| *start).collect();
    let places = byte_places(markdown, &characters);
    let mut marks = places.into_iter().zip(starts.iter().map(|(_, page)| *page));
    let mut mark = marks.next();
    let mut out = String::with_capacity(markdown.len());
    let mut from = 0;
    let end = markdown.len()..markdown.len();
    for gap in breaks(markdown).chain([end]) {
        // A page that starts inside of a break starts after it.
        while let Some((place, page)) = mark.filter(|(place, _)| *place <= gap.start) {
            push(&mut out, markdown, from..place);
            out.push_str(&page_mark(page));
            from = place;
            mark = marks.next();
        }
        push(&mut out, markdown, from..gap.start);
        if !gap.is_empty() {
            out.push_str("\n\n");
        }
        while let Some((_, page)) = mark.filter(|(place, _)| *place < gap.end) {
            out.push_str(&page_mark(page));
            mark = marks.next();
        }
        from = gap.end;
    }
    out
}

fn push(out: &mut String, text: &str, range: Range<usize>) {
    out.push_str(text.get(range).unwrap_or_default());
}

fn page_mark(page: u64) -> String {
    format!("{MARK} {page} -->\n\n")
}

/// Only the page breaks say where a page ends.
fn at_breaks(markdown: &str, first_page: u64) -> String {
    let mut from = 0;
    let end = markdown.len()..markdown.len();
    let mut pages = Vec::new();
    for (page, gap) in (first_page..).zip(breaks(markdown).chain([end])) {
        let text = markdown.get(from..gap.start).unwrap_or_default().trim();
        if !text.is_empty() {
            pages.push(format!("{}{text}", page_mark(page)));
        }
        from = gap.end;
    }
    pages.join("\n\n")
}

/// The page breaks with the empty lines around them.
fn breaks(markdown: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut from = 0;
    let starts = markdown.match_indices(PAGE_BREAK).map(|(start, _)| start);
    starts.map(move |start| {
        let before = markdown.get(from..start).unwrap_or_default();
        let start = from + before.trim_end_matches('\n').len();
        let end = from + before.len() + PAGE_BREAK.len();
        let after = markdown.get(end..).unwrap_or_default();
        from = markdown.len() - after.trim_start_matches('\n').len();
        start..from
    })
}

/// The place in bytes of each place in characters. The text is read one time, so a long text with many pages is fast. A place behind
/// the end is the end.
pub(super) fn byte_places(text: &str, characters: &[usize]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..characters.len()).collect();
    let wanted = |index: &usize| characters.get(*index).copied().unwrap_or_default();
    order.sort_by_key(wanted);
    let mut places = vec![text.len(); characters.len()];
    let mut order = order.into_iter().peekable();
    for (character, (byte, _)) in text.char_indices().enumerate() {
        while let Some(index) = order.next_if(|index| wanted(index) <= character) {
            if let Some(place) = places.get_mut(index) {
                *place = byte;
            }
        }
        if order.peek().is_none() {
            break;
        }
    }
    places
}
