//! Finds the parts of a result that a model reads.

use std::borrow::Cow;
use std::collections::HashSet;

use super::is_document;
use super::pages::byte_places;
use crate::result::{AnalyzedContent, Segment};

/// The parts in the order of the text.
///
/// A classifier gives the whole file with its segments, and also a part of its own for each segment that another analyzer read. The
/// whole file is split into its segments then. A segment with a part of its own is not shown two times.
pub(super) fn parts(contents: &[AnalyzedContent]) -> Vec<Cow<'_, AnalyzedContent>> {
    let own: HashSet<&str> = contents
        .iter()
        .filter(|content| is_document(content) && has_category(content))
        .filter_map(|content| content.path.as_deref())
        .collect();
    let mut parts = Vec::new();
    let mut is_split = false;
    for content in contents {
        if is_document(content) && !content.segments.is_empty() && !has_category(content) {
            is_split = true;
            parts.extend(split(content, &own).map(Cow::Owned));
        } else {
            parts.push(Cow::Borrowed(content));
        }
    }
    if is_split {
        let page = |content: &Cow<'_, AnalyzedContent>| {
            let page = content.start_page_number;
            page.filter(|_| is_document(content)).unwrap_or_default()
        };
        parts.sort_by_key(page);
    }
    parts
}

fn has_category(content: &AnalyzedContent) -> bool {
    content
        .category
        .as_deref()
        .is_some_and(|name| !name.is_empty())
}

/// One part for each segment that has no part of its own.
fn split<'a>(
    file: &'a AnalyzedContent,
    own: &HashSet<&str>,
) -> impl Iterator<Item = AnalyzedContent> + use<'a> {
    let folder = file.path.as_deref().unwrap_or_default();
    let is_new = |segment: &&Segment| {
        let id = segment.segment_id.as_deref().filter(|id| !id.is_empty());
        id.is_none_or(|id| !own.contains(format!("{folder}/{id}").as_str()))
    };
    let segments: Vec<_> = file.segments.iter().filter(is_new).collect();
    let markdown = file.markdown.as_deref().unwrap_or_default();
    let ends = segments.iter().map(|segment| {
        let span = segment.span.unwrap_or_default();
        [span.offset, span.offset.saturating_add(span.length)]
    });
    let places = byte_places(markdown, &ends.flatten().collect::<Vec<_>>());
    let places: Vec<_> = places.as_chunks::<2>().0.to_vec();
    segments
        .into_iter()
        .zip(places)
        .map(move |(segment, place)| {
            let [start, end] = place;
            let text = markdown.get(start..end);
            AnalyzedContent {
                kind: file.kind.clone(),
                mime_type: file.mime_type.clone(),
                category: segment.category.clone(),
                markdown: text.map(str::to_owned),
                start_page_number: segment.start_page_number,
                end_page_number: segment.end_page_number,
                ..AnalyzedContent::default()
            }
        })
}
