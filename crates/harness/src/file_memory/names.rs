//! The names of the files.

/// The list of the notes.
pub(super) const INDEX: &str = "memories.md";
const DESCRIPTION: &str = "_description.md";

/// The file with the description of a note. It has no extension of the note, so `a.md` and `a.txt` share one description, as in Python.
pub(super) fn description_of(name: &str) -> String {
    let stem = match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    };
    format!("{stem}{DESCRIPTION}")
}

/// True for a file that is no note.
pub(super) fn is_internal(name: &str) -> bool {
    let name = name.to_lowercase();
    name == INDEX || name.ends_with(DESCRIPTION)
}
