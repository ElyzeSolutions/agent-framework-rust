//! Completes citations when the whole answer is there. The service sends the address of a document apart from its citation.

use std::collections::HashMap;

use agent_framework_core::types::{Annotation, ContentKind, JsonMap, Message, ToolOutput};
use serde_json::Value;

use super::contents_of;
use super::json::Fields;

/// The addresses of documents in one output of Azure AI Search. A document without an address keeps its place.
pub(super) fn search_addresses(output: &Value) -> Vec<Option<String>> {
    let parsed: Value;
    let output = if let Value::String(text) = output {
        parsed = serde_json::from_str(text).unwrap_or_default();
        &parsed
    } else {
        output
    };
    let addresses = output.list("get_urls").iter().map(Value::as_str);
    addresses
        .map(|address| address.filter(|it| !it.is_empty()).map(str::to_owned))
        .collect()
}

/// Adds the address of its document to each citation of Azure AI Search.
///
/// Such a citation has only the title `doc_3`. The number counts the documents of all searches of the answer.
pub(super) fn add_search_addresses(messages: &mut [Message], addresses: &[Option<String>]) {
    if addresses.is_empty() {
        return;
    }
    for citation in citations(messages) {
        let has_file = citation.text("file_id").is_some_and(|id| !id.is_empty());
        let number = citation
            .title()
            .and_then(|title| title.strip_prefix("doc_"))
            .filter(|number| number.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|number| number.parse::<usize>().ok());
        let address = number.and_then(|number| addresses.get(number)?.as_deref());
        if let Some(address) = address.filter(|_| !has_file) {
            add_missing(citation, "get_url", address);
        }
    }
}

const SEARCH_INDEX: &str = "mcp://searchindex/";

/// Adds the title and the source of its document to each citation of a search index behind an MCP server.
pub(super) fn add_search_documents(messages: &mut [Message]) {
    let is_cited = citations(messages).any(|citation| document_id(citation).is_some());
    if !is_cited {
        return;
    }
    let mut documents = HashMap::new();
    for content in messages.iter().flat_map(|message| &message.contents) {
        if let ContentKind::McpResult(result) = &content.kind {
            match &result.output {
                Some(output) => read_output(output, &mut documents),
                // An output that is no text is only in the item of the provider.
                None => {
                    if let Some(item) = content.raw.get::<Value>() {
                        read_value(item.get("output"), &mut documents);
                    }
                }
            }
        }
    }
    for citation in citations(messages) {
        let Some(id) = document_id(citation) else {
            continue;
        };
        let Some(document) = documents.get(&id) else {
            continue;
        };
        add_missing(citation, "mcp_document_id", &id);
        for (key, name) in [("title", "document_title"), ("source", "source")] {
            if let Some(text) = document.get(key).and_then(Value::as_str)
                && !text.is_empty()
            {
                add_missing(citation, name, text);
            }
        }
    }
}

fn citations(messages: &mut [Message]) -> impl Iterator<Item = &mut Annotation> {
    let texts = contents_of(messages).filter(|content| content.as_text().is_some());
    let notes = texts.flat_map(|content| content.annotations.iter_mut().flatten());
    notes.filter(|note| note.text("type") == Some("citation"))
}

/// Adds a property that is not there yet.
fn add_missing(citation: &mut Annotation, key: &str, value: &str) {
    let props = citation
        .0
        .entry("additional_properties")
        .or_insert(Value::Null);
    if !props.is_object() {
        *props = Value::Object(JsonMap::new());
    }
    if let Some(props) = props.as_object_mut() {
        props.entry(key).or_insert_with(|| Value::from(value));
    }
}

fn document_id(citation: &Annotation) -> Option<String> {
    let mut names = [citation.url(), citation.title()].into_iter().flatten();
    let id = names.find_map(|name| name.strip_prefix(SEARCH_INDEX))?;
    id.split(['?', '#']).next().map(str::to_owned)
}

type Documents = HashMap<String, JsonMap>;

fn read_output(output: &ToolOutput, documents: &mut Documents) {
    match output {
        ToolOutput::Content(content) => read_text(content.as_text(), documents),
        ToolOutput::List(list) => list.iter().for_each(|part| read_output(part, documents)),
        ToolOutput::Json(value) => read_value(Some(value), documents),
    }
}

fn read_value(value: Option<&Value>, documents: &mut Documents) {
    match value {
        Some(Value::Array(list)) => list
            .iter()
            .for_each(|part| read_value(Some(part), documents)),
        Some(value) => read_text(value.as_str(), documents),
        None => {}
    }
}

/// Finds the JSON objects between other text.
fn read_text(text: Option<&str>, documents: &mut Documents) {
    let mut rest = text.unwrap_or_default();
    while let Some(start) = rest.find('{') {
        rest = rest.get(start..).unwrap_or_default();
        let mut parsed = serde_json::Deserializer::from_str(rest).into_iter::<JsonMap>();
        let length = match parsed.next() {
            Some(Ok(document)) => {
                if let Some(Value::String(id)) = document.get("id")
                    && !id.is_empty()
                {
                    documents.insert(id.clone(), document);
                }
                parsed.byte_offset()
            }
            _ => 1,
        };
        rest = rest.get(length..).unwrap_or_default();
    }
}
