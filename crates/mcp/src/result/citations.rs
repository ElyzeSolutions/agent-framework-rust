//! Citations of web addresses that a server adds to its result.
//!
//! A server can put them on the whole result, on one block, or on both. A citation of a block can have a place in its text. The
//! protocol counts UTF-16 units there, and the framework counts characters.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Annotation, Content, JsonMap};
use serde_json::{Value, json};

/// Two citations with the same key are the same citation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    url: String,
    title: Option<String>,
    start: Option<i64>,
    end: Option<i64>,
}

fn read(value: &Value) -> Option<Key> {
    let text = |key| value.get(key).and_then(Value::as_str);
    let url = text("url").filter(|url| !url.trim().is_empty())?;
    if text("type") != Some("url_citation") {
        return None;
    }
    let offset = |key| value.get(key).and_then(Value::as_i64);
    Some(Key {
        url: url.to_owned(),
        title: text("title").map(str::to_owned),
        start: offset("start_index"),
        end: offset("end_index"),
    })
}

fn annotation(key: &Key) -> Annotation {
    let citation = Annotation::citation().with("url", key.url.as_str());
    match &key.title {
        Some(title) => citation.with("title", title.as_str()),
        None => citation,
    }
}

/// Converts places in a text from UTF-16 units to characters.
struct Offsets {
    units: usize,
    /// The place of the second unit of each character that has two.
    seconds: Vec<usize>,
}

impl Offsets {
    fn new(text: &str) -> Self {
        let mut offsets = Self {
            units: 0,
            seconds: Vec::new(),
        };
        for character in text.chars() {
            if character.len_utf16() == 2 {
                offsets.seconds.push(offsets.units + 1);
            }
            offsets.units += character.len_utf16();
        }
        offsets
    }

    /// `None`: the place is outside of the text or inside of a character.
    fn characters(&self, units: i64) -> Option<usize> {
        let units = usize::try_from(units).ok().filter(|at| *at <= self.units)?;
        let before = self.seconds.binary_search(&units).err()?;
        Some(units - before)
    }

    fn span(&self, key: &Key) -> Option<Value> {
        let (start, end) = key.start.zip(key.end).filter(|(start, end)| start <= end)?;
        let (start, end) = self.characters(start).zip(self.characters(end))?;
        Some(json!([{ "type": "text_span", "start_index": start, "end_index": end }]))
    }
}

/// The citations of a block: in its own `_meta`, and in the one of its resource.
fn of_block(block: &Value) -> Vec<Key> {
    let metas = [
        block.get("_meta"),
        block
            .get("resource")
            .and_then(|resource| resource.get("_meta")),
    ];
    let lists = metas.into_iter().flatten();
    lists
        .flat_map(|meta| list(meta.get("annotations")))
        .collect()
}

fn list(annotations: Option<&Value>) -> Vec<Key> {
    let entries = annotations.and_then(Value::as_array);
    entries.into_iter().flatten().filter_map(read).collect()
}

fn of_result(result: &JsonMap) -> Vec<Key> {
    let structured = result.get("structuredContent");
    list(structured.and_then(|structured| structured.get("annotations")))
}

fn add(content: &mut Content, citations: Vec<Annotation>) {
    if !citations.is_empty() {
        content
            .annotations
            .get_or_insert_default()
            .extend(citations);
    }
}

/// Puts all citations on the structured content, without a place: its text is another one.
pub(super) fn on_structured(
    result: &JsonMap,
    blocks: &[Value],
    mut structured: Content,
) -> Content {
    if super::is_failure(result) {
        return structured;
    }
    let all = of_result(result)
        .into_iter()
        .chain(blocks.iter().flat_map(of_block));
    let mut seen = HashSet::new();
    let citations = all
        .filter(|key| seen.insert(key.clone()))
        .map(|key| annotation(&key))
        .collect();
    add(&mut structured, citations);
    structured
}

/// The rule "structured content first": it takes the place of the contents, but not of a text with citations. `contents` are made only when
/// they are needed.
pub(super) fn structured_first(
    result: &JsonMap,
    blocks: &[Value],
    contents: impl FnOnce() -> Vec<Content>,
    structured: Option<Content>,
) -> Vec<Content> {
    let of_blocks: Vec<Vec<Key>> = blocks.iter().map(of_block).collect();
    let whole = of_result(result);
    let is_cited = !whole.is_empty() || of_blocks.iter().any(|keys| !keys.is_empty());
    if super::is_failure(result) || !is_cited {
        return structured.map_or_else(contents, |structured| vec![structured]);
    }
    let mut contents = contents();
    let has_text = contents
        .iter()
        .any(|content| content.as_text().is_some_and(|text| !text.is_empty()));
    let structured = match structured {
        Some(structured) if !has_text => return vec![on_structured(result, blocks, structured)],
        structured => structured,
    };
    let mut on_blocks: HashMap<Key, usize> = HashMap::new();
    for (content, keys) in contents.iter_mut().zip(of_blocks) {
        if !keys.is_empty() {
            on_block(content, keys, &mut on_blocks);
        }
    }
    let Some(mut structured) = structured else {
        return contents;
    };
    // The whole result repeats the citations of its blocks. Only the others are new.
    let is_new = |key: &Key| match on_blocks.get_mut(key) {
        Some(count) if *count > 0 => {
            *count -= 1;
            false
        }
        _ => true,
    };
    let mut is_new = is_new;
    let rest = whole.iter().filter(|key| is_new(key)).map(annotation);
    add(&mut structured, rest.collect());
    contents.push(structured);
    contents
}

fn on_block(content: &mut Content, keys: Vec<Key>, on_blocks: &mut HashMap<Key, usize>) {
    let offsets = content.as_text().map(Offsets::new);
    let mut seen = HashSet::new();
    let mut citations = Vec::new();
    for key in keys {
        if !seen.insert(key.clone()) {
            continue;
        }
        let citation = annotation(&key);
        citations.push(match offsets.as_ref().and_then(|text| text.span(&key)) {
            Some(regions) => citation.with("annotated_regions", regions),
            None => citation,
        });
        *on_blocks.entry(key).or_default() += 1;
    }
    add(content, citations);
}
