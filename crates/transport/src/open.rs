use std::sync::Arc;
use std::time::Duration;

use crate::{Transport, TransportError};

/// Opens the ready transport for a client whose user chose none. `silence` is the longest time without a byte of the service.
///
/// # Errors
///
/// The address is not a URL, the TLS library does not start, or the feature `reqwest` is off. Without it the user of the client must
/// bring a transport.
#[cfg(feature = "reqwest")]
pub fn open(
    address: &str,
    silence: Option<Duration>,
) -> Result<Arc<dyn Transport>, TransportError> {
    let mut transport = crate::HttpTransport::new(address)?;
    if let Some(silence) = silence {
        transport = transport.with_silence(silence);
    }
    Ok(Arc::new(transport))
}

/// The feature `reqwest` is off, so this is always an error: the user of the client must bring a transport.
///
/// # Errors
///
/// Always.
#[cfg(not(feature = "reqwest"))]
pub fn open(_: &str, _: Option<Duration>) -> Result<Arc<dyn Transport>, TransportError> {
    let text = "the feature `reqwest` is off, so the client needs a transport";
    Err(TransportError::new(crate::TransportErrorKind::Other, text))
}
