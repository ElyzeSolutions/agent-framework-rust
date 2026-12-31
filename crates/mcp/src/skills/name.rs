//! Names of the documents of a skill. The model writes them, so they must not lead out of the skill.

/// How many times a name can be percent-encoded. No honest name comes near.
const MAX_DECODINGS: usize = 32;

/// The address of the folder of a skill, from the address of its `SKILL.md`.
pub(super) fn root(skill_md: &str) -> String {
    let folder = skill_md.strip_suffix("SKILL.md").unwrap_or(skill_md);
    if folder.len() < skill_md.len() || folder.ends_with('/') {
        folder.to_owned()
    } else {
        format!("{folder}/")
    }
}

/// The name with `/` between its parts, or `None` when it is not safe.
///
/// The server decides in the end what an address means. This check keeps an attempt to leave the folder away from the server, also when
/// it is percent-encoded some times.
pub(super) fn safe(name: &str) -> Option<String> {
    if name.trim().is_empty() {
        return None;
    }
    let name = name.replace('\\', "/");
    is_inside(&name).then_some(name)
}

/// True when a name with `/` between its parts stays in the folder.
pub(super) fn is_inside(name: &str) -> bool {
    // The query and the fragment are no part of the path, but only when their mark is written out.
    let end = name.find(['?', '#']).unwrap_or(name.len());
    let (path, suffix) = name.split_at(end);
    let (Some(path), Some(suffix)) = (decode_all(path), decode_all(suffix)) else {
        return false;
    };
    let goes_up = || {
        let mut parts = path.split(['/', '?', '#']);
        // A reader of addresses can cut blanks at the end.
        parts.any(|part| part.trim_end_matches(' ') == "..")
    };
    let has_control = path.chars().chain(suffix.chars()).any(char::is_control);
    !(path.starts_with('/') || path.contains("://") || goes_up() || has_control)
}

/// Decodes until nothing changes. `None`: it is encoded too many times.
pub(super) fn decode_all(text: &str) -> Option<String> {
    let mut text = text.to_owned();
    for _ in 0..=MAX_DECODINGS {
        let decoded = decode(&text).replace('\\', "/");
        if decoded == text {
            return Some(text);
        }
        text = decoded;
    }
    None
}

/// Decodes `%41` one time. A `%` without two digits stays.
fn decode(text: &str) -> String {
    let digit = |byte: Option<&u8>| char::from(*byte?).to_digit(16);
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, tail)) = rest.split_first() {
        let digits = (digit(tail.first()), digit(tail.get(1)));
        if let (b'%', (Some(high), Some(low))) = (*first, digits)
            && let Ok(byte) = u8::try_from(high * 16 + low)
        {
            bytes.push(byte);
            rest = tail.get(2..).unwrap_or_default();
        } else {
            bytes.push(*first);
            rest = tail;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
