//! File names for ids that somebody else chose.

use std::fmt::Write;

use sha2::{Digest, Sha256};

/// The longest name with a readable code. A longer one becomes a hash.
const LONGEST: usize = 180;

/// True when an id can be the name of a file as it is.
///
/// Only small letters, digits, `.`, `_` and `-` are safe. A file system can treat `A` and `a` as one name, and two spellings of `é`
/// too.
#[must_use]
pub fn is_safe_name(id: &str) -> bool {
    let is_safe = |letter: char| matches!(letter, 'a'..='z' | '0'..='9' | '.' | '_' | '-');
    !id.is_empty()
        && !id.starts_with('.')
        && !id.ends_with('.')
        && id.chars().all(is_safe)
        && !is_device(id.split('.').next().unwrap_or(id))
}

/// Windows opens a device for these names, also with an extension.
fn is_device(stem: &str) -> bool {
    let with_number = ["com", "lpt"]
        .iter()
        .find_map(|device| stem.strip_prefix(device));
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || with_number.is_some_and(|number| matches!(number.as_bytes(), [b'1'..=b'9']))
}

/// A name for a file or a folder. Two different ids never get the same name, on any file system.
///
/// A safe id stays readable. Another one is written in Base32 after the prefix, and a very long one as its SHA-256. The prefix starts
/// with `~`, so it cannot be the start of a safe id. The names are the ones of the Python version.
///
/// ```
/// use agent_framework_agent::files::safe_name;
///
/// assert_eq!(safe_name("chat-42", "~session-"), "chat-42");
/// assert_eq!(safe_name("../chat", "~session-"), "~session-fyxc6y3imf2a");
/// ```
#[must_use]
pub fn safe_name(id: &str, prefix: &str) -> String {
    if is_safe_name(id) {
        return id.to_owned();
    }
    let mut name = prefix.to_owned();
    write_base32(&mut name, id.as_bytes());
    if name.len() <= LONGEST {
        return name;
    }
    // A minus is no letter of Base32, so a hash is never the code of another id.
    let mut name = format!("{prefix}sha256-");
    for byte in Sha256::digest(id.as_bytes()) {
        // Writing to a text never fails.
        let _ = write!(name, "{byte:02x}");
    }
    name
}

/// Base32 with small letters and without `=`.
fn write_base32(text: &mut String, bytes: &[u8]) {
    let letter = |five_bits: u8| match five_bits {
        0..=25 => char::from(b'a' + five_bits),
        _ => char::from(b'2' + five_bits - 26),
    };
    for chunk in bytes.chunks(5) {
        let bits = (0..5).fold(0_u64, |bits, place| {
            bits << 8 | u64::from(chunk.get(place).copied().unwrap_or_default())
        });
        let letters = (chunk.len() * 8).div_ceil(5);
        for place in 0..letters {
            let five_bits = bits >> (35 - 5 * place) & 31;
            text.push(letter(u8::try_from(five_bits).unwrap_or_default()));
        }
    }
}
