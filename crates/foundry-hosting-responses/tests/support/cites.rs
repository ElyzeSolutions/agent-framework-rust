//! Tools that name their sources.

use agent_framework_core::types::{AgentResponseUpdate, Annotation, Content, Message, Role};
use agent_framework_testkit::agent_update;
use serde_json::{Value, json};

use super::{call, content};

pub(crate) const PYTHON: &str = "https://www.python.org/downloads/release/python-31315/";
pub(crate) const DOCS: &str = "https://docs.python.org/3/whatsnew/3.13.html";
const TITLE: &str = "Python 3.13.15";

pub(crate) fn annotation(value: Value) -> Annotation {
    serde_json::from_value(value).unwrap()
}

/// A text with annotations.
pub(crate) fn cited(text: &str, notes: Vec<Annotation>) -> Content {
    let mut content = Content::text(text);
    content.annotations = Some(notes);
    content
}

fn span(start: usize, end: usize) -> Value {
    json!([{"type": "text_span", "start_index": start, "end_index": end}])
}

pub(crate) fn url_note(start: usize, end: usize) -> Annotation {
    annotation(json!({
        "type": "citation", "url": PYTHON, "title": TITLE, "annotated_regions": span(start, end),
    }))
}

/// The same, but its place is in the source and not in the text.
pub(crate) fn source_note(start: usize, end: usize) -> Annotation {
    url_note(start, end).with("annotated_regions_coordinate_space", "source")
}

/// A page without a place in the text.
pub(crate) fn page(url: &str, title: &str) -> Annotation {
    annotation(json!({"type": "citation", "url": url, "title": title}))
}

pub(crate) fn url_of(url: &str, title: &str, start: usize, end: usize) -> Value {
    json!({"type": "url_citation", "url": url, "title": title, "start_index": start, "end_index": end})
}

pub(crate) fn url(start: usize, end: usize) -> Value {
    url_of(PYTHON, TITLE, start, end)
}

/// The pages of [`search_result`] at the end of a text.
pub(crate) fn pages(text: &str) -> Vec<Value> {
    let end = text.chars().count();
    vec![url(end, end), url_of(DOCS, "What's New", end, end)]
}

/// The result of a search with two pages that a caller can see.
pub(crate) fn search_result(call_id: &str) -> Content {
    let first = vec![url_note(0, 6), page(DOCS, "What's New")];
    let file = page("notes.txt", "File").with("file_id", "file_123");
    let second = vec![
        page(PYTHON, "Duplicate title"),
        page("javascript:alert(1)", "Unsafe"),
        file,
    ];
    result_with(
        call_id,
        vec![
            cited("Python 3.13.15 is the latest release.", first),
            cited("{\"annotations\": []}", second),
        ],
    )
}

pub(crate) fn result_with(call_id: &str, contents: Vec<Content>) -> Content {
    Content::function_result(call_id, contents)
}

pub(crate) fn update(role: Role, id: Option<&str>, contents: Vec<Content>) -> AgentResponseUpdate {
    let mut update = agent_update(id, contents);
    update.role = Some(role);
    update
}

/// The assistant says a message with an id.
pub(crate) fn says(id: &str, text: &str) -> AgentResponseUpdate {
    agent_update(Some(id), vec![Content::text(text)])
}

/// A call of a tool and its result.
pub(crate) fn tool(name: &str, call_id: &str, result: Content) -> Vec<AgentResponseUpdate> {
    vec![
        agent_update(
            Some(&format!("msg_{call_id}")),
            vec![call(call_id, name, json!({}))],
        ),
        update(
            Role::TOOL,
            Some(&format!("msg_result_{call_id}")),
            vec![result],
        ),
    ]
}

/// A search and then the answer.
pub(crate) fn search_updates(answer: &str) -> Vec<AgentResponseUpdate> {
    let mut updates = tool("web_search", "call_1", search_result("call_1"));
    updates.push(says("msg_answer", answer));
    updates
}

/// The result of a tool at an MCP server, with metadata.
pub(crate) fn result_with_meta(call_id: &str, meta: &Value) -> Content {
    let text = "Created the requested file.";
    content(json!({
        "type": "function_result", "call_id": call_id, "result": text,
        "additional_properties": {agent_framework_mcp::HOST_PAYLOAD: {
            "content": [{"type": "text", "text": text, "_meta": meta}], "isError": false,
        }},
    }))
}

pub(crate) fn container_file(call_id: &str, container: &str, file: &str, name: &str) -> Content {
    let files = json!([{"file_id": file, "filename": name}]).to_string();
    result_with_meta(
        call_id,
        &json!({"container_id": container, "container_file_citations": files}),
    )
}

pub(crate) fn container_cite(container: &str, file: &str, name: &str) -> Value {
    json!({
        "type": "container_file_citation", "container_id": container, "file_id": file, "filename": name,
        "start_index": 9, "end_index": 9 + name.chars().count(),
    })
}

/// A tool writes a file, and the last text names it.
pub(crate) fn container_updates() -> Vec<AgentResponseUpdate> {
    let file = container_file("call_1", "cntr_123", "cfile_123", "result.txt");
    let mut updates = tool("code_interpreter", "call_1", file);
    updates.push(says("msg_preparing", "Preparing the download."));
    updates.push(says("msg_final", "Download result.txt"));
    updates
}

pub(crate) fn container_note() -> Value {
    container_cite("cntr_123", "cfile_123", "result.txt")
}

const FILE_NAME: &str = "brambleglass-kestrel-st731.txt";

pub(crate) fn file_note() -> Annotation {
    annotation(json!({
        "type": "citation", "file_id": "file_123", "url": FILE_NAME, "additional_properties": {"index": 0},
    }))
}

pub(crate) fn file_cite() -> Value {
    json!({"type": "file_citation", "file_id": "file_123", "filename": FILE_NAME, "index": 0})
}

/// A message of the assistant with these contents.
pub(crate) fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

pub(crate) const FILE_SEARCH: &str = "fs_68c9a3f2e5d48190a3b6c0a1f2e3d4c50f9a8b7c6d5e4f3a";
pub(crate) const WEB_SEARCH: &str = "ws_68c9a3f2e5d48190a3b6c0a1f2e3d4c50f9a8b7c6d5e4f3a";

pub(crate) fn found() -> Value {
    json!({
        "file_id": "file_123", "filename": FILE_NAME, "score": 0.92, "text": "Kestrel notes.",
        "attributes": {"team": "birds"},
    })
}

/// A search in files at the provider: the call and the result.
pub(crate) fn file_search(id: &str, query: &str, status: &str, results: Value) -> [Content; 2] {
    [
        content(json!({
            "type": "search_tool_call", "call_id": id, "tool_name": "file_search",
            "arguments": {"queries": [query]}, "status": "in_progress",
        })),
        content(json!({
            "type": "search_tool_result", "call_id": id, "tool_name": "file_search",
            "result": {"results": results}, "status": status, "raw_representation": {"queries": [query]},
        })),
    ]
}

/// The item for such a search.
pub(crate) fn file_search_item(id: &str, query: &str, status: &str, results: Value) -> Value {
    json!({"type": "file_search_call", "id": id, "status": status, "queries": [query], "results": results})
}
