//! New headers of a person after the server refused the old ones.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

use agent_framework_core::Values;
use http::HeaderMap;
use tokio::sync::watch;

use super::Core;
use super::connection::Connection;
use super::pool::Trim;
use crate::Refusal;
use crate::credentials::{CallHeaders, Identity};

/// The work of the program that uses a connection now, with the values of its run. They say who the person is.
#[derive(Default)]
pub(crate) struct Visits(watch::Sender<BTreeMap<u64, Values>>);

impl Visits {
    fn newest(&self) -> Option<Values> {
        let visits = self.0.borrow();
        visits.last_key_value().map(|(_, values)| values.clone())
    }

    /// Waits until nobody uses the connection.
    async fn end(&self) {
        let _ = self.0.subscribe().wait_for(BTreeMap::is_empty).await;
    }
}

/// A connection in use.
pub(crate) struct Visit {
    connection: Arc<Connection>,
    number: Option<u64>,
    /// The last field: the connection is free when it goes away.
    _trim: Trim,
}

impl Visit {
    pub(super) const fn new(connection: Arc<Connection>, trim: Trim) -> Self {
        Self {
            connection,
            number: None,
            _trim: trim,
        }
    }

    /// Keeps the values as long as the connection is in use.
    pub(super) fn with(mut self, values: Values) -> Self {
        self.connection.visits.0.send_modify(|visits| {
            let number = visits.last_key_value().map_or(0, |(last, _)| last + 1);
            visits.insert(number, values);
            self.number = Some(number);
        });
        self
    }
}

impl Deref for Visit {
    type Target = Arc<Connection>;

    fn deref(&self) -> &Arc<Connection> {
        &self.connection
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        if let Some(number) = self.number {
            self.connection.visits.0.send_modify(|visits| {
                visits.remove(&number);
            });
        }
    }
}

impl Core {
    /// Asks the program for new headers in place of the refused ones. True: the connection has other ones now.
    pub(crate) async fn renew_headers(&self, connection: &Connection, refusal: &Refusal) -> bool {
        let Some(credentials) = &self.settings.credentials else {
            return false;
        };
        let server = self.settings.name.as_str();
        if !connection.identity.is_named() {
            tracing::debug!(
                server,
                "the headers have no person, so nobody is asked for new ones"
            );
            return false;
        }
        let _only_one = connection.renewing.lock().await;
        if connection.headers.get() != refusal.sent {
            // Another request asked already.
            return true;
        }
        let Some(values) = connection.visits.newest() else {
            return false;
        };
        let answer = tokio::select! {
            answer = credentials.headers_after(&values, refusal) => answer,
            () = connection.visits.end() => return false,
        };
        match answer {
            Ok(Some(call)) if Identity::of(&call) == connection.identity => {
                connection.headers.set(self.with_fixed(call));
                connection.headers.get() != refusal.sent
            }
            Ok(Some(_)) => {
                tracing::warn!(
                    server,
                    "the new headers are of another person and are not used"
                );
                false
            }
            Ok(None) => false,
            Err(error) => {
                let kind = error.kind();
                tracing::warn!(server, ?kind, "the program could not get new headers");
                false
            }
        }
    }

    /// The headers of the settings and of the person. The ones of the person win.
    pub(super) fn with_fixed(&self, call: CallHeaders) -> HeaderMap {
        let mut headers = self.settings.headers.clone();
        for name in call.headers.keys() {
            headers.remove(name);
        }
        headers.extend(call.headers);
        headers
    }
}
