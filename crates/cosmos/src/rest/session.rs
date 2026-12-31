//! Session tokens. With them a client always reads what it wrote.

/// True when a token is newer than another one of the same part.
///
/// A token is `<version>#<number>#...`, or `-1#<number>` in an old form. A token in an unknown form counts as newer, because the
/// service gave it last.
pub(super) fn newer(token: &str, old: &str) -> bool {
    match (position(token), position(old)) {
        (Some(new), Some(old)) => new >= old,
        _ => true,
    }
}

fn position(token: &str) -> Option<(i64, i64)> {
    match token.split_once('#') {
        Some((version, rest)) => {
            let number = rest.split('#').next()?;
            Some((version.parse().ok()?, number.parse().ok()?))
        }
        None => Some((-1, token.parse().ok()?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_token() {
        assert!(newer("-1#11", "-1#9"));
        assert!(!newer("-1#9", "-1#11"));
        assert!(newer("2#5#1=4", "1#90#1=80"));
        assert!(!newer("1#7#1=9", "1#8#1=1"));
        assert!(newer("something", "1#8"));
        assert!(newer("12", "11"));
    }
}
