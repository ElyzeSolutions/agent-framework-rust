//! The parts of a `data:` address.
//!
//! All readers use this one parser. So the check of an address, the search for its media type and the read of its bytes agree.

use crate::{Error, ErrorKind, Result};

/// A `data:` address in its parts, as RFC 2397 defines them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DataUri<'a> {
    /// The media type without parameters such as `charset`. An address without one means `text/plain`.
    pub media_type: &'a str,
    /// The data is base64. If not, it is text with percent codes.
    pub is_base64: bool,
    /// The data as it is in the address.
    pub payload: &'a str,
}

impl<'a> DataUri<'a> {
    /// Splits an address. It does not decode the data.
    ///
    /// # Errors
    ///
    /// The address does not start with `data:`, has no comma, or names an encoding that is not `base64` at the end.
    pub fn parse(uri: &'a str) -> Result<Self> {
        let wrong = |message: String| Error::new(ErrorKind::Content, message);
        let rest = uri
            .strip_prefix("data:")
            .ok_or_else(|| wrong("Data URI must start with 'data:'".to_owned()))?;
        // Only the part before the first comma counts. The data can hold the text `;base64,` too.
        let (head, payload) = rest.split_once(',').ok_or_else(|| {
            wrong("Data URI must contain a comma separating metadata and data".to_owned())
        })?;
        let mut parts = head.split(';');
        let media_type = parts
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("text/plain");
        let mut is_base64 = false;
        for parameter in parts {
            if is_base64 {
                return Err(wrong(
                    "Data URI 'base64' marker must be the last parameter".to_owned(),
                ));
            }
            if parameter == "base64" {
                is_base64 = true;
            } else if !parameter.is_empty() && !parameter.contains('=') {
                return Err(wrong(format!("Unsupported data URI encoding: {parameter}")));
            }
        }
        Ok(Self {
            media_type,
            is_base64,
            payload,
        })
    }
}
