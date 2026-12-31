//! The first two lines of a table.

/// The number of cells in a row. A single sign has none.
pub(super) fn cells(text: &str) -> usize {
    let text = text.trim_matches([' ', '\t']);
    let text = text.strip_prefix('|').unwrap_or(text);
    if text.is_empty() {
        return 0;
    }
    let mut count = 1;
    let mut escaped = false;
    let mut open = false;
    for char in text.chars() {
        open = false;
        match char {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '|' => {
                count += 1;
                open = true;
            }
            _ => {}
        }
    }
    // A sign at the end closes the last cell and starts no new one.
    if open { count - 1 } else { count }
}

/// The number of cells, when the line is the separator under the names of the columns: `|---|:--:|`.
pub(super) fn separator(text: &str) -> Option<usize> {
    if !text.contains(['|', ':']) {
        return None;
    }
    let text = text.trim_matches([' ', '\t']);
    let text = text.strip_prefix('|').unwrap_or(text);
    let text = text.strip_suffix('|').unwrap_or(text);
    let mut count = 0;
    for cell in text.split('|') {
        let cell = cell.trim_matches([' ', '\t']);
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        if cell.is_empty() || !cell.bytes().all(|byte| byte == b'-') {
            return None;
        }
        count += 1;
    }
    Some(count)
}
