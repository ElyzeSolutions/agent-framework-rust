//! The ids of the service: `<prefix>_<partition key><random letters>`.
//!
//! All ids of a conversation have the same partition key, so the store of the service keeps them together.

use uuid::Uuid;

/// The partition key of today's form: 16 hexadecimal letters and `00`.
const PARTITION: usize = 18;
const BODY: usize = PARTITION + 32;
/// An older form has 32 random letters first, and then a partition key of 16 letters.
const OLD_BODY: usize = 48;
const OLD_PARTITION: usize = 16;

fn body(id: &str) -> Option<(&str, &str)> {
    let (prefix, body) = id.split_once('_')?;
    let is_plain = |letter: u8| letter.is_ascii_alphanumeric() || letter == b'_' || letter == b'-';
    let is_id = !prefix.is_empty() && matches!(body.len(), BODY | OLD_BODY);
    // An id becomes a part of an address and of the name of a file.
    (is_id && id.bytes().all(is_plain)).then_some((prefix, body))
}

/// The partition key of an id.
pub(crate) fn partition_key(id: &str) -> Option<&str> {
    let (_, body) = body(id)?;
    if body.len() == BODY {
        body.get(..PARTITION)
    } else {
        body.get(OLD_BODY - OLD_PARTITION..)
    }
}

/// True when the text has the form of an id.
pub(crate) fn is_valid(id: &str) -> bool {
    body(id).is_some()
}

/// True for the id of an answer.
pub(crate) fn is_response_id(id: &str) -> bool {
    body(id).is_some_and(|(prefix, _)| prefix == "caresp")
}

/// A new id with the partition key of `near`, or with a new one when `near` is not an id.
pub(crate) fn new_id(prefix: &str, near: &str) -> String {
    let random = Uuid::new_v4().simple();
    match partition_key(near) {
        Some(key) if key.len() == OLD_PARTITION => format!("{prefix}_{key}00{random}"),
        Some(key) => format!("{prefix}_{key}{random}"),
        None => {
            let key = Uuid::new_v4().simple().to_string();
            // The letters at both ends are random. In the middle are the ones for the version.
            let (start, end) = (key.get(..8), key.get(24..));
            let (start, end) = (start.unwrap_or_default(), end.unwrap_or_default());
            format!("{prefix}_{start}{end}00{random}")
        }
    }
}

/// The prefix for an item with this type. `None`: the service has no such item.
pub(crate) fn prefix_of(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "message" => "msg",
        "output_message" => "om",
        "function_call" => "fc",
        "function_call_output" => "fco",
        "reasoning" => "rs",
        "file_search_call" => "fs",
        "web_search_call" => "ws",
        "code_interpreter_call" => "ci",
        "image_generation_call" => "ig",
        "mcp_call" => "mcp",
        "mcp_list_tools" => "mcpl",
        "mcp_approval_request" => "mcpr",
        "mcp_approval_response" => "mcpa",
        "custom_tool_call" => "ctc",
        "custom_tool_call_output" => "ctco",
        "computer_call" => "cu",
        "computer_call_output" => "cuo",
        "local_shell_call" | "shell_call" => "lsh",
        "local_shell_call_output" | "shell_call_output" => "lsho",
        "apply_patch_call" => "ap",
        "apply_patch_call_output" => "apo",
        "compaction" => "cmp",
        "program" => "prog",
        "program_output" => "progo",
        "additional_tools" => "adt",
        "memory_search_call" => "mem",
        "tool_search_call" => "ts",
        "tool_search_output" => "tso",
        _ => return None,
    })
}
