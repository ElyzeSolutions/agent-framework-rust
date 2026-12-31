//! Lists such as `key1=value1,key2=value2`.

use percent_encoding::percent_decode_str;

/// The pairs of a list. A part without `=` or without a name is left out. A value can have `%20` and other escaped letters, as the
/// specification says.
pub(crate) fn read(list: &str) -> Vec<(String, String)> {
    let parts = list.split(',').filter_map(|part| part.split_once('='));
    parts
        .map(|(name, value)| {
            let value = percent_decode_str(value.trim()).decode_utf8_lossy();
            (name.trim().to_owned(), value.into_owned())
        })
        .filter(|(name, _)| !name.is_empty())
        .collect()
}
