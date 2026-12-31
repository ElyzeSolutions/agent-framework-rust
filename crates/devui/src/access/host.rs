//! The name of a computer in an address.

use std::net::IpAddr;

/// The name in a `Host` header, in small letters and without the port. An IPv6 address keeps its brackets.
///
/// A value with a wrong form comes back as it is, so it fits no name of a list.
#[must_use]
pub fn hostname(header: &str) -> String {
    let host = header.trim().to_ascii_lowercase();
    if host.starts_with('[') {
        let end = host.find(']').map(|end| host.split_at(end + 1));
        return match end {
            Some((name, rest)) if rest.is_empty() || is_port(rest) => name.to_owned(),
            _ => host,
        };
    }
    match host.split_once(':') {
        // More than one colon is an IPv6 address without brackets, which has no port.
        Some((name, port)) if !port.contains(':') => name.to_owned(),
        _ => host,
    }
}

fn is_port(rest: &str) -> bool {
    let digits = rest.strip_prefix(':').unwrap_or_default();
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// True when only programs of the own computer reach this name.
#[must_use]
pub fn is_own_computer(host: &str) -> bool {
    let host = host.trim();
    let inner = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'));
    let address = inner.unwrap_or(host).parse::<IpAddr>();
    host.eq_ignore_ascii_case("localhost") || address.is_ok_and(|address| address.is_loopback())
}
