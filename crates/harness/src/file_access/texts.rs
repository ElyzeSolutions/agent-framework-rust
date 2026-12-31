//! The texts that tell the model how to use the files.

/// The instructions when the program sets no own ones.
pub(super) const INSTRUCTIONS: &str = "\
## File Access\n\
You have access to a shared file storage area via the `file_access_*` tools for reading, writing, and managing files.\n\
These files persist beyond the current session and may be shared across sessions or agents.\n\
Use these tools to read input data provided by the user, write output artifacts, and manage any files the user has \
asked you to work with.\n\
\n\
- Never delete or overwrite existing files unless the user has explicitly asked you to do so.\n\
- Files may be organized into subdirectories. Use `file_access_ls` to explore the tree level by level, or \
`file_access_grep` to search file contents recursively across the whole store.\n\
- To change part of a file, find the line numbers with `file_access_grep`, read the range around them with \
`file_access_read_lines`, then edit with `file_access_replace_lines`. Reading the whole file first is rarely \
necessary.";

/// The end of the instructions when the files belong to one session or scope.
pub(super) const SCOPED: &str = "\
\n\
- Your file workspace is isolated to the current session or configured scope: files written here are not visible \
outside that workspace.";

/// What the tool `read` does.
pub(super) const READ: &str = "\
Read the content of a file by name. Returns the file content or a message indicating the file could not be read. Line \
numbers count lines split on \\n only: a lone \\r never starts a new line, each line keeps its own terminator, and \
content ending in a newline has a final empty line.";

/// What the tool `read_lines` does.
pub(super) const READ_LINES: &str = "\
Read part of a file by 1-based inclusive line number; omit end_line to read to the end of the file, and an end_line \
past the last line is clamped. Each line is prefixed with its number and a tab; everything after that tab is verbatim, \
including the line's own terminator, so it can be reused as a `new_line` value by `file_access_replace_lines`, which \
may have the same configured prefix as this tool. Line numbers count lines split on \\n only: a lone \\r never starts \
a new line, each line keeps its own terminator, and content ending in a newline has a final empty line.";

/// What the tool `ls` does.
pub(super) const LS: &str = "\
List the direct child files and subdirectories of a directory. Omit ``directory`` (or pass an empty string) to list \
the root. To enumerate a subdirectory, pass its relative path, for example ``\"reports\"`` or ``\"reports/2024\"``. \
Optionally filter entries with a ``glob_pattern`` (e.g. ``\"*.md\"``). Subdirectories are listed before files, and \
each entry is ``{\"name\": <name>, \"type\": \"file\"|\"directory\"}``.";

/// What the tool `grep` does.
pub(super) const GREP: &str = "\
Search the contents of files in the store using a case-insensitive regular expression.\n\
\n\
The search runs recursively across all subdirectories. Optionally restrict the search to a\n\
``directory`` (relative path), and filter which files to search using a glob ``glob_pattern``\n\
matched against each file's path relative to that directory.\n\
The glob uses fnmatch semantics where ``*`` matches any characters including ``/``: use\n\
``\"*.md\"`` to match markdown files at any depth,\n\
or ``\"reports/*\"`` to restrict the search to the ``reports`` subtree.\n\
Leave empty or omit to search all files.\n\
Returns matching results whose file_name values are paths relative to the store root\n\
(directly usable with `file_access_read`, which may have the same configured prefix as this tool),\n\
along with snippets and matching lines with line numbers.\n\
Stores are expected to report each matching line verbatim, including its own line\n\
terminator, so it can normally be reused as a `new_line` value by `file_access_replace_lines`\n\
with the same optional prefix; a custom store may not, so prefer `file_access_read_lines`\n\
with the same optional prefix when the exact text matters.\n\
Line numbers count lines split on \\n only, with a final empty line when content ends in a\n\
newline.\n\
The regex_pattern must be 256 characters or fewer.";

/// What the tool `write` does.
pub(super) const WRITE: &str = "\
Write a file with the given name and content. By default, does not overwrite an existing file unless overwrite is set \
to true.";

/// What the tool `delete` does.
pub(super) const DELETE: &str = "\
Delete a file by name.";

/// What the tool `replace` does.
pub(super) const REPLACE: &str = "\
Replace occurrences of old_string with new_string in a file. Fails if old_string is not found, or if it occurs more \
than once and replace_all is false. Returns the number of occurrences replaced.";

/// What the tool `replace_lines` does.
pub(super) const REPLACE_LINES: &str = "\
Replace lines in a file. Provide a list of edits, each with a 1-based line_number and a literal new_line (include your \
own trailing newline); an empty new_line deletes the line, including its line break. Fails on out-of-range or \
duplicate line numbers. Line numbers count lines split on \\n only: a lone \\r never starts a new line, each line \
keeps its own terminator, and content ending in a newline has a final empty line.";
