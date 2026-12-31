//! Shows an open map in `Debug`.

use std::fmt;

use agent_framework_core::types::JsonMap;

/// Only the names: a value can be a header with a credential.
pub(crate) struct Names<'a>(pub(crate) &'a JsonMap);

impl fmt::Debug for Names<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}
