//! What the model reads about a file. The words are the ones of the Python version.

/// How the model uses the tools.
pub(super) const TOOL_RULES: &str = "Tool usage guidelines:\n\
- Use file_search ONLY when answering questions about document content.\n\
- Use list_documents() for status queries (e.g. 'list docs', 'what's uploaded?').\n\
- Do NOT call file_search for status queries — it wastes tokens.";

pub(super) const LIST_DESCRIPTION: &str = "List all documents that have been uploaded in this session with their analysis status \
(analyzing, uploading, ready, or failed).";

pub(super) fn duplicate(name: &str) -> String {
    format!(
        "The user tried to upload '{name}', but a file with that name was already uploaded earlier in this session. The new upload was \
rejected and was not analyzed. Tell the user that a file with the same name already exists and they need to rename the file before \
uploading again."
    )
}

pub(super) fn no_data(name: &str) -> String {
    format!("Could not extract file data from '{name}'.")
}

pub(super) fn running(name: &str) -> String {
    format!("Document '{name}' is being analyzed. Ask about it again in a moment.")
}

pub(super) fn not_analyzed(name: &str, error: &str) -> String {
    format!("Could not analyze '{name}': {error}")
}

pub(super) fn analysis_failed(name: &str, error: &str) -> String {
    format!("Document '{name}' analysis failed: {error}")
}

pub(super) fn new_content(name: &str) -> String {
    format!(
        "The user just uploaded '{name}'. It has been analyzed using Azure Content Understanding. The document content (markdown) and \
extracted fields (YAML front matter) are provided above. If the user's question is ambiguous, prioritize this most recently uploaded \
document. Use specific field values and cite page numbers when answering."
    )
}

pub(super) fn late_content(name: &str) -> String {
    format!("Document '{name}' analysis is now complete. The content is provided above.")
}

pub(super) fn new_indexed(name: &str) -> String {
    format!(
        "The user just uploaded '{name}'. It has been analyzed using Azure Content Understanding and indexed in a vector store. \
{}",
        search_for(name)
    )
}

pub(super) fn late_indexed(name: &str) -> String {
    format!(
        "Document '{name}' analysis is now complete, and the document is indexed in the vector store. {}",
        search_for(name)
    )
}

fn search_for(name: &str) -> String {
    format!(
        "When using file_search, include '{name}' in your query to retrieve content from this specific document."
    )
}

pub(super) fn indexing(name: &str) -> String {
    format!(
        "Document '{name}' has been analyzed and is being indexed. Ask about it again in a moment."
    )
}

pub(super) fn not_uploaded(name: &str) -> String {
    format!(
        "Document '{name}' was analyzed but failed to upload to the vector store. The document content is not available for search."
    )
}

pub(super) fn no_text(name: &str) -> String {
    format!(
        "Document '{name}' was analyzed, but no text was found in it. file_search does not find it. All that is known about it is \
provided above."
    )
}

pub(super) fn empty(name: &str) -> String {
    format!("Document '{name}' was analyzed, but nothing was found in it.")
}
