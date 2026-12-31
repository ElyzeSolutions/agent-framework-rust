//! Citations: the ones of the model, and the ones of tools that belong to a later text.

use std::collections::BTreeMap;

use agent_framework_core::types::{Annotation, Content, CoordinateSpace, FunctionResult, JsonMap};
use agent_framework_mcp::HOST_PAYLOAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::failure::{Failure, Result};

const FILES: &str = "_foundry_pending_container_file_citations";
const PAGES: &str = "_foundry_pending_url_citations";
const MOST_PAGES: usize = 100;
const MOST_BYTES: usize = 64 * 1024;

fn filled<'a>(map: &'a JsonMap, key: &str) -> Option<&'a str> {
    let text = map.get(key).and_then(Value::as_str);
    text.filter(|text| !text.is_empty())
}

/// The citations of a text in the form of the protocol. One that the protocol has no form for is left out.
pub(crate) fn annotations(notes: Option<&[Annotation]>) -> Vec<Value> {
    let notes = notes.unwrap_or_default().iter();
    let notes = notes.filter(|note| note.text("type") == Some("citation"));
    notes.flat_map(annotation).collect()
}

fn annotation(note: &Annotation) -> Vec<Value> {
    let empty = JsonMap::new();
    let more = note.0.get("additional_properties");
    let more = more.and_then(Value::as_object).unwrap_or(&empty);
    let index = more.get("index").and_then(Value::as_u64);
    let (file, url) = (filled(&note.0, "file_id"), filled(&note.0, "url"));
    let has_file = note.0.get("file_id").is_some_and(|id| match id {
        Value::Null => false,
        Value::String(id) => !id.is_empty(),
        _ => true,
    });
    let at_text = |entry: Value| {
        let spans = note.text_spans(CoordinateSpace::Content).into_iter();
        let entries = spans.map(|(start, end)| {
            let mut entry = entry.clone();
            if let Some(entry) = entry.as_object_mut() {
                entry.insert("start_index".to_owned(), Value::from(start));
                entry.insert("end_index".to_owned(), Value::from(end));
            }
            entry
        });
        entries.collect()
    };
    match (filled(more, "container_id"), file, url, index) {
        (Some(container), Some(file), url, _) => at_text(json!({
            "type": "container_file_citation", "container_id": container, "file_id": file, "filename": url.unwrap_or_default(),
        })),
        (_, _, Some(url), _) if !has_file => {
            let title = note.title().unwrap_or_default();
            at_text(json!({"type": "url_citation", "url": url, "title": title}))
        }
        (_, Some(file), Some(url), Some(index)) => {
            vec![json!({"type": "file_citation", "file_id": file, "filename": url, "index": index})]
        }
        (_, Some(file), _, Some(index)) => {
            vec![json!({"type": "file_path", "file_id": file, "index": index})]
        }
        _ => Vec::new(),
    }
}

/// A file that a tool wrote into a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ContainerFile {
    pub(crate) container_id: String,
    pub(crate) file_id: String,
    pub(crate) filename: String,
}

/// The files that a tool of an MCP server names in the private part of its result.
pub(crate) fn container_files(content: &Content) -> Vec<ContainerFile> {
    let payload = content.additional_properties.get(HOST_PAYLOAD);
    let Some(payload) = payload.and_then(Value::as_object) else {
        return Vec::new();
    };
    let items = payload.get("content").and_then(Value::as_array);
    let items = items.into_iter().flatten().filter_map(Value::as_object);
    let blocks = std::iter::once(payload).chain(items);
    let blocks = blocks.filter_map(|block| block.get("_meta")?.as_object());
    blocks.flat_map(files_of).collect()
}

fn files_of(metadata: &JsonMap) -> Vec<ContainerFile> {
    let entries = match metadata.get("container_file_citations") {
        // The parser refuses JSON that is nested too deeply.
        Some(Value::String(text)) => serde_json::from_str(text).unwrap_or_default(),
        Some(other) => other.clone(),
        None => Value::Null,
    };
    let entries = match entries {
        Value::Array(entries) => entries,
        entry @ Value::Object(_) => vec![entry],
        _ => Vec::new(),
    };
    let shared = filled(metadata, "container_id");
    let file = |entry: &Value| {
        let entry = entry.as_object()?;
        let own = entry.get("container_id").filter(|id| match id {
            Value::Null => false,
            Value::String(id) => !id.is_empty(),
            _ => true,
        });
        Some(ContainerFile {
            container_id: match own {
                Some(own) => own.as_str()?.to_owned(),
                None => shared?.to_owned(),
            },
            file_id: filled(entry, "file_id")?.to_owned(),
            filename: filled(entry, "filename")?.to_owned(),
        })
    };
    entries.iter().filter_map(file).collect()
}

/// The pages that the result of a tool cites.
fn pages_of<'a>(
    content: &'a Content,
    result: &'a FunctionResult,
) -> impl Iterator<Item = (&'a str, &'a str)> {
    let parts = result.items.as_deref().unwrap_or_default().iter();
    let notes = std::iter::once(content).chain(parts);
    let notes = notes.flat_map(|content| content.annotations.as_deref().unwrap_or_default());
    notes.filter_map(|note| {
        let is_page = note.text("type") == Some("citation") && filled(&note.0, "file_id").is_none();
        let url = note.url().filter(|_| is_page)?;
        let (scheme, _) = url.split_once(':')?;
        let is_web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
        is_web.then(|| (url, note.title().unwrap_or_default()))
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Page {
    url: String,
    title: String,
}

/// Copies the citations that wait from the notes of one answer to the ones of another.
pub(super) fn copy_notes(from: &JsonMap, to: &mut JsonMap) {
    for name in [FILES, PAGES] {
        if let Some(waiting) = from.get(name) {
            to.insert(name.to_owned(), waiting.clone());
        }
    }
}

/// Citations of tools that wait for a text of the model.
#[derive(Debug, Default)]
pub(crate) struct Sources {
    /// By the name of the file, in the order of the tools.
    files: Vec<ContainerFile>,
    pages: Vec<Page>,
    page_bytes: usize,
}

impl Sources {
    /// Reads what the notes of the host have.
    pub(crate) fn restored(notes: &mut JsonMap) -> Result<Self> {
        let mut sources = Self::default();
        if let Some(files) = notes.get(FILES) {
            let files: Vec<ContainerFile> =
                serde_json::from_value(files.clone()).map_err(|_| {
                    Failure::broken("The persisted container file citations are invalid.")
                })?;
            let is_whole = |file: &ContainerFile| {
                !(file.container_id.is_empty()
                    || file.file_id.is_empty()
                    || file.filename.is_empty())
            };
            if !files.iter().all(is_whole) {
                return Err(Failure::broken(
                    "The persisted container file citations are invalid.",
                ));
            }
            for file in files {
                sources.add_file(file);
            }
        }
        if let Some(pages) = notes.get(PAGES) {
            let wrong = || Failure::broken("The persisted URL citations are invalid.");
            let pages: Vec<Page> = serde_json::from_value(pages.clone()).map_err(|_| wrong())?;
            if pages.iter().any(|page| page.url.is_empty()) {
                return Err(wrong());
            }
            let mut fits = true;
            for page in pages {
                fits &= sources.add_page(&page.url, &page.title);
            }
            sources.save_pages(fits, notes);
        }
        Ok(sources)
    }

    fn add_file(&mut self, file: ContainerFile) {
        match self
            .files
            .iter_mut()
            .find(|old| old.filename == file.filename)
        {
            Some(old) => *old = file,
            None => self.files.push(file),
        }
    }

    fn add_page(&mut self, url: &str, title: &str) -> bool {
        if self.pages.iter().any(|page| page.url == url) {
            return true;
        }
        let size = url.len().saturating_add(title.len());
        if self.pages.len() >= MOST_PAGES || self.page_bytes.saturating_add(size) > MOST_BYTES {
            return false;
        }
        self.page_bytes += size;
        self.pages.push(Page {
            url: url.to_owned(),
            title: title.to_owned(),
        });
        true
    }

    fn save_files(&self, notes: &mut JsonMap) {
        if self.files.is_empty() {
            notes.remove(FILES);
        } else {
            notes.insert(FILES.to_owned(), json!(self.files));
        }
    }

    fn save_pages(&self, fits: bool, notes: &mut JsonMap) {
        if !fits {
            tracing::warn!(
                "Pending URL citations exceeded the hosted source limits; excess sources were skipped."
            );
        }
        if self.pages.is_empty() {
            notes.remove(PAGES);
        } else {
            notes.insert(PAGES.to_owned(), json!(self.pages));
        }
    }

    /// Keeps the files and the pages of a result for the next text.
    pub(crate) fn add_result(
        &mut self,
        content: &Content,
        result: &FunctionResult,
        notes: &mut JsonMap,
    ) {
        let files = container_files(content);
        if !files.is_empty() {
            for file in files {
                self.add_file(file);
            }
            self.save_files(notes);
        }
        self.add_pages(content, result, notes);
    }

    /// Keeps only the pages of a result.
    pub(crate) fn add_pages(
        &mut self,
        content: &Content,
        result: &FunctionResult,
        notes: &mut JsonMap,
    ) {
        let (mut fits, mut has_any) = (true, false);
        for (url, title) in pages_of(content, result) {
            has_any = true;
            fits &= self.add_page(url, title);
        }
        if has_any {
            self.save_pages(fits, notes);
        }
    }

    /// Forgets all of them.
    pub(crate) fn clear(&mut self, notes: &mut JsonMap) {
        *self = Self::default();
        notes.remove(FILES);
        notes.remove(PAGES);
    }

    /// The citations of the files that this text names. Each file counts one time.
    pub(crate) fn take_files(&mut self, text: &str, notes: &mut JsonMap) -> Vec<Value> {
        if self.files.is_empty() {
            return Vec::new();
        }
        let mut found = Vec::new();
        for file in &self.files {
            for start in places(text, &file.filename) {
                let end = start + file.filename.len();
                if stands_alone(text, start, end) {
                    found.push((start, end, file));
                }
            }
        }
        // A longer name wins, because a shorter one can be a part of it.
        found
            .sort_by_key(|(start, end, file)| (usize::MAX - (end - start), *start, &file.filename));
        let mut chosen: BTreeMap<usize, (usize, &ContainerFile)> = BTreeMap::new();
        for (start, end, file) in found {
            let is_free = chosen.iter().all(|(other, (other_end, other_file))| {
                other_file.filename != file.filename && (end <= *other || *other_end <= start)
            });
            if is_free {
                chosen.insert(start, (end, file));
            }
        }
        let letters = |end: usize| text.get(..end).unwrap_or_default().chars().count();
        let citation = |(start, (end, file)): (&usize, &(usize, &ContainerFile))| {
            json!({
                "type": "container_file_citation",
                "container_id": file.container_id,
                "file_id": file.file_id,
                "filename": file.filename,
                "start_index": letters(*start),
                "end_index": letters(*end),
            })
        };
        let citations: Vec<_> = chosen.iter().map(citation).collect();
        let used: Vec<String> = chosen
            .values()
            .map(|(_, file)| file.filename.clone())
            .collect();
        if !used.is_empty() {
            self.files.retain(|file| !used.contains(&file.filename));
            self.save_files(notes);
        }
        citations
    }

    /// The pages for the end of the last text, without the ones that `cited` has.
    pub(crate) fn take_pages(
        &mut self,
        text: &str,
        cited: &[Value],
        notes: &mut JsonMap,
    ) -> Vec<Value> {
        if text.is_empty() || self.pages.is_empty() {
            return Vec::new();
        }
        let is_cited = |page: &Page| {
            cited.iter().any(|note| {
                note.get("type").and_then(Value::as_str) == Some("url_citation")
                    && note.get("url").and_then(Value::as_str) == Some(&page.url)
            })
        };
        let end = text.chars().count();
        let pages = std::mem::take(&mut self.pages);
        self.page_bytes = 0;
        notes.remove(PAGES);
        let pages = pages.iter().filter(|page| !is_cited(page));
        let citation = |page: &Page| {
            json!({
                "type": "url_citation", "url": page.url, "title": page.title, "start_index": end, "end_index": end,
            })
        };
        pages.map(citation).collect()
    }
}

/// All places of a name in a text, also the ones that share letters.
fn places<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    let step = name.chars().next().map_or(1, char::len_utf8);
    let mut from = 0;
    std::iter::from_fn(move || {
        let start = from + text.get(from..)?.find(name)?;
        from = start + step;
        Some(start)
    })
}

/// True when the name of a file is not a part of a longer name.
fn stands_alone(text: &str, start: usize, end: usize) -> bool {
    let is_name = |letter: char| letter.is_alphanumeric() || "._-".contains(letter);
    let before = text.get(..start).and_then(|text| text.chars().next_back());
    let after = text.get(end..).and_then(|text| text.chars().next());
    !before.is_some_and(is_name) && !after.is_some_and(is_name)
}
