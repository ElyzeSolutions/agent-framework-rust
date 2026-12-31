//! Names that live as long as the program.

/// Keeps the names for ever. A program registers its code once, so this does not grow.
pub(crate) fn for_ever(names: impl IntoIterator<Item = String>) -> &'static [&'static str] {
    let names = names.into_iter().map(one);
    Vec::leak(names.collect())
}

/// Keeps one name for ever.
pub(crate) fn one(name: String) -> &'static str {
    String::leak(name)
}
