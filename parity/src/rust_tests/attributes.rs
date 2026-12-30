//! What the attributes of a test or a module say.

use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, Lit, Meta, Token};

/// Does a test run? The smaller value wins when more than one attribute has a say.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Runs {
    /// `#[ignore]`
    Never,
    /// `#[cfg(...)]` or `#[cfg_attr(..., ignore)]`: the source does not show if the condition is true.
    Perhaps,
    Always,
}

/// Accepts `#[test]` and the forms of the async runtimes, such as `#[tokio::test]`.
pub fn is_test(line: &Attribute) -> bool {
    let last = line.path().segments.last();
    last.is_some_and(|last| last.ident == "test")
}

pub fn runs(lines: &[Attribute]) -> Runs {
    let each = lines.iter().map(|line| {
        if line.path().is_ident("cfg_attr") {
            let mut added = added(line).into_iter();
            let has_a_say = added.any(|meta| stops(&meta).is_some());
            has_a_say.then_some(Runs::Perhaps)
        } else {
            stops(&line.meta)
        }
    });
    each.flatten().min().unwrap_or(Runs::Always)
}

/// `#[ignore]` without a text, also behind a condition.
pub fn is_ignored_without_reason(lines: &[Attribute]) -> bool {
    let added: Vec<Meta> = lines.iter().flat_map(added).collect();
    let mut all = lines.iter().map(|line| &line.meta).chain(&added);
    all.any(|meta| match meta {
        Meta::NameValue(pair) if meta.path().is_ident("ignore") => {
            text(&pair.value).is_none_or(|reason| reason.trim().is_empty())
        }
        _ => meta.path().is_ident("ignore"),
    })
}

/// Reads the text in `#[name = "text"]`.
pub fn text_of(line: &Attribute, name: &str) -> Option<String> {
    match &line.meta {
        Meta::NameValue(pair) if pair.path.is_ident(name) => text(&pair.value),
        _ => None,
    }
}

fn stops(meta: &Meta) -> Option<Runs> {
    if meta.path().is_ident("ignore") {
        return Some(Runs::Never);
    }
    let is_true = |condition: Meta| condition.path().is_ident("test");
    let is_cfg_test = || {
        meta.require_list()
            .is_ok_and(|list| list.parse_args().is_ok_and(is_true))
    };
    // `#[cfg(test)]` is always true here.
    (meta.path().is_ident("cfg") && !is_cfg_test()).then_some(Runs::Perhaps)
}

/// The attributes that `#[cfg_attr(condition, ...)]` adds.
fn added(line: &Attribute) -> Vec<Meta> {
    if !line.path().is_ident("cfg_attr") {
        return Vec::new();
    }
    let list = Punctuated::<Meta, Token![,]>::parse_terminated;
    let parts = line.parse_args_with(list).unwrap_or_default();
    parts.into_iter().skip(1).collect()
}

fn text(value: &Expr) -> Option<String> {
    match value {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(text) => Some(text.value()),
            _ => None,
        },
        _ => None,
    }
}
