//! An address that a server wants the person to open.

use std::fmt;
use std::net::IpAddr;

/// The longest address. A browser takes no longer one in each case, and no person can read it.
const MAX_ADDRESS: usize = 8 * 1024;

/// An address that a server wants the person to open. Nothing opens or reads it here, and the program must not do it without a yes of the
/// person who saw all of it.
///
/// It has the scheme `https`, or `http` for this computer, and neither a name nor a password in it. `Debug` shows only the host, because
/// the rest can be a secret.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ElicitationAddress {
    /// The whole address, for the person.
    pub url: String,
    /// The host. A screen should make it stand out: `bank.example.com.evil.example` belongs to `evil.example`.
    pub host: String,
}

impl ElicitationAddress {
    /// `None`: the address is not safe to show as a link.
    pub(super) fn read(address: &str) -> Option<Self> {
        if address.len() > MAX_ADDRESS {
            return None;
        }
        let url = reqwest::Url::parse(address).ok()?;
        let host = url.host_str()?.to_owned();
        let is_safe = match url.scheme() {
            "https" => true,
            "http" => is_this_computer(&host),
            _ => false,
        };
        let has_person = !url.username().is_empty() || url.password().is_some();
        // The text of the parser and not the one of the server: what the person sees is what a browser opens.
        let url = String::from(url);
        (is_safe && !has_person).then_some(Self { url, host })
    }

    /// True when the host has letters that are not of the Latin alphabet, as `xn--pple-43d.com`. They can look like the ones of a known
    /// name.
    #[must_use]
    pub fn has_foreign_letters(&self) -> bool {
        self.host.split('.').any(|part| part.starts_with("xn--"))
    }
}

impl fmt::Debug for ElicitationAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ElicitationAddress")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

fn is_this_computer(host: &str) -> bool {
    let number = host.trim_start_matches('[').trim_end_matches(']');
    let number = number.parse::<IpAddr>();
    host == "localhost" || number.is_ok_and(|number| number.is_loopback())
}
