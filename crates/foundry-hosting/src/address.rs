//! Reads the parts of an address that a caller gave. It is strict: what is unclear is refused.

/// The parts of an address that decide where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Address<'a> {
    /// In small letters.
    pub(crate) scheme: String,
    /// The part between `//` and the path.
    pub(crate) authority: &'a str,
    /// The path, the query and the fragment.
    pub(crate) rest: &'a str,
}

/// The host of an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Host<'a> {
    pub(crate) has_user: bool,
    /// Without the brackets of an IPv6 address.
    pub(crate) name: &'a str,
    pub(crate) is_ipv6: bool,
    pub(crate) port: Option<u16>,
}

/// True for a name of a scheme as `https`.
pub(crate) fn is_scheme(name: &str) -> bool {
    let mut letters = name.chars();
    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && letters.all(|letter| letter.is_ascii_alphanumeric() || "+-.".contains(letter))
}

/// True when the text has a space or a letter that a browser would remove.
pub(crate) fn has_hidden_letters(text: &str) -> bool {
    text.chars()
        .any(|letter| letter.is_whitespace() || letter.is_control())
}

impl<'a> Address<'a> {
    pub(crate) fn read(text: &'a str) -> Option<Self> {
        let (scheme, after) = text.split_once(':')?;
        if !is_scheme(scheme) {
            return None;
        }
        let (authority, rest) = match after.strip_prefix("//") {
            Some(after) => after.split_at(after.find(['/', '?', '#']).unwrap_or(after.len())),
            None => ("", after),
        };
        Some(Self {
            scheme: scheme.to_ascii_lowercase(),
            authority,
            rest,
        })
    }

    /// The host. An address without a host, or with one that programs read in different ways, has none.
    pub(crate) fn host(&self) -> Option<Host<'a>> {
        let (user, place) = match self.authority.rsplit_once('@') {
            Some((user, place)) => (Some(user), place),
            None => (None, self.authority),
        };
        let (name, port, is_ipv6) = if let Some(after) = place.strip_prefix('[') {
            let (name, port) = after.split_once(']')?;
            name.parse::<std::net::Ipv6Addr>().ok()?;
            let port = match port.strip_prefix(':') {
                Some(port) => Some(port),
                None if port.is_empty() => None,
                None => return None,
            };
            (name, port, true)
        } else {
            match place.split_once(':') {
                Some((name, port)) => (name, Some(port), false),
                None => (place, None, false),
            }
        };
        let is_plain = |letter: char| letter.is_ascii_graphic() && !"[]\\:".contains(letter);
        if name.is_empty() || (!is_ipv6 && !name.chars().all(is_plain)) {
            return None;
        }
        let port = match port.filter(|port| !port.is_empty()) {
            Some(port) if port.bytes().all(|digit| digit.is_ascii_digit()) => {
                Some(port.parse().ok()?)
            }
            Some(_) => return None,
            None => None,
        };
        Some(Host {
            has_user: user.is_some(),
            name,
            is_ipv6,
            port,
        })
    }
}
