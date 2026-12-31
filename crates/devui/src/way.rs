//! The ready way to another server.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::Transport;

/// Opens it. `wrong` is the text for an address that is not valid.
pub(crate) fn open(address: &str, wrong: &str) -> Result<Arc<dyn Transport>> {
    if !cfg!(feature = "http") {
        let text = "The feature `http` is off, so the program must bring a transport.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    agent_framework_transport::open(address, None)
        .map_err(|error| Error::new(ErrorKind::InvalidValue, wrong).with_source(error))
}
