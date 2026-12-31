//! The texts that tell the model how to use its notes.

/// The instructions when the program sets no own ones.
pub(super) const INSTRUCTIONS: &str = "\
## File Based Memory\n\
You have access to a session-scoped, file-based memory system via the `file_memory_*` tools for storing and retrieving \
information across interactions. These files act as your working memory for the current session and are isolated from \
other sessions. Use these tools to store plans, memories, processing results, or downloaded data.\n\
\n\
- Use descriptive file names (e.g., \"projectarchitecture.md\", \"userpreferences.md\").\n\
- Include a description when writing a file to help with future discovery.\n\
- Before starting new tasks, use file_memory_ls and file_memory_grep to check for relevant existing memories to avoid \
duplicate work.\n\
- Keep memories up-to-date by overwriting files when information changes.\n\
- When you receive large amounts of data (e.g., downloaded web pages, API responses, research results), write them to \
files if they will be required later, so that they are not lost when older context is compacted or truncated. This \
ensures important data remains accessible across long-running sessions.";

/// What the tool `write` does.
pub(super) const WRITE: &str = "\
Write a memory file with the given name and content. Overwrites the file if it already exists. Include a description \
for large files to provide a summary that helps with future discovery.";

/// What the tool `read` does.
pub(super) const READ: &str = "\
Read the content of a memory file by name. Returns the file content or a message indicating the file was not found. \
Line numbers count lines split on \\n only: a lone \\r never starts a new line, each line keeps its own terminator, \
and content ending in a newline has a final empty line.";

/// What the tool `delete` does.
pub(super) const DELETE: &str = "\
Delete a memory file by name. Also removes its companion description file if one exists.";

/// What the tool `ls` does.
pub(super) const LS: &str = "\
List all memory files with their descriptions (if available). Optionally filter file names with a glob_pattern (e.g. \
\"*.md\"). Internal files (description sidecars and the memory index) are not shown. Each entry is {\"name\": <name>, \
\"type\": \"file\", \"description\": <desc-or-null>}.";

/// What the tool `grep` does.
pub(super) const GREP: &str = "\
Search memory file contents using a case-insensitive regular expression. Optionally filter which files to search using \
a glob pattern (e.g., \"*.md\", \"research*\"). Returns matching file names, content snippets, and matching lines with \
line numbers. The regex_pattern must be 256 characters or fewer.";

/// What the tool `replace` does.
pub(super) const REPLACE: &str = "\
Replace occurrences of old_string with new_string in a memory file. Fails if old_string is not found, or if it occurs \
more than once and replace_all is false. Returns the number of occurrences replaced.";

/// What the tool `replace_lines` does.
pub(super) const REPLACE_LINES: &str = "\
Replace lines in a memory file. Provide a list of edits, each with a 1-based line_number and a literal new_line \
(include your own trailing newline); an empty new_line deletes the line, including its line break. Fails on \
out-of-range or duplicate line numbers. Line numbers count lines split on \\n only: a lone \\r never starts a new \
line, each line keeps its own terminator, and content ending in a newline has a final empty line.";
