//! The tests that each store runs.
//!
//! A store has this crate with the feature `conformance` as a dev-dependency, and one test:
//!
//! ```
//! use agent_framework_vectors::InMemoryStore;
//! use agent_framework_vectors::conformance::Suite;
//!
//! # async fn run() {
//! let store = InMemoryStore::new();
//! Suite::new().run(&store).await.assert();
//! # }
//! ```
//!
//! The suite makes its own collections, with a name that nobody else has, and deletes them at the end. It reads the
//! [`Capabilities`](crate::store::Capabilities) of the store: a kind of search that the store does not have is not tested. A check that the
//! store cannot pass for a good reason goes away with [`Suite::skip`].
//!
//! A store that writes a query text also uses [`check_translation`]. It needs no database: it proves that no value gets into the text.

mod filters;
mod hostile;
mod keyed;
mod keys;
mod life;
mod records;
mod report;
mod search;
mod stage;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;

pub use hostile::{HOSTILE_TEXTS, MARKER, check_translation};
pub use report::{Outcome, Report};

use crate::definition::Field;
use crate::store::VectorStore;
use stage::{Failure, Stage};

type Check = for<'a> fn(&'a Stage<'a>) -> BoxFuture<'a, Result<(), Failure>>;

/// Each check with its name.
const CHECKS: &[(&str, Check)] = &[
    ("life_cycle", |stage| Box::pin(life::life_cycle(stage))),
    ("unknown_options", |stage| {
        Box::pin(life::unknown_options(stage))
    }),
    ("round_trip", |stage| Box::pin(records::round_trip(stage))),
    ("order_of_keys", |stage| {
        Box::pin(records::order_of_keys(stage))
    }),
    ("replace", |stage| Box::pin(records::replace(stage))),
    ("delete", |stage| Box::pin(records::delete(stage))),
    ("list_order", |stage| Box::pin(records::list_order(stage))),
    ("pages", |stage| Box::pin(records::pages(stage))),
    ("big_batch", |stage| Box::pin(records::big_batch(stage))),
    ("same_time", |stage| Box::pin(records::same_time(stage))),
    ("integer_keys", |stage| Box::pin(keys::integer_keys(stage))),
    ("uuid_keys", |stage| Box::pin(keys::uuid_keys(stage))),
    ("auto_keys", |stage| Box::pin(keys::auto_keys(stage))),
    ("hostile_keys", |stage| Box::pin(keys::hostile_keys(stage))),
    ("filters", |stage| Box::pin(filters::operators(stage))),
    ("filter_groups", |stage| Box::pin(filters::groups(stage))),
    ("hostile_values", |stage| {
        Box::pin(filters::hostile_values(stage))
    }),
    ("search", |stage| Box::pin(search::order_and_pages(stage))),
    ("search_filter", |stage| {
        Box::pin(search::filter_before_top(stage))
    }),
    ("search_threshold", |stage| {
        Box::pin(search::threshold(stage))
    }),
    ("search_vectors", |stage| Box::pin(search::vectors(stage))),
    ("search_empty", |stage| Box::pin(search::empty(stage))),
    ("search_dropped", |stage| Box::pin(search::dropped(stage))),
    ("metrics", |stage| Box::pin(search::metrics(stage))),
    ("elements", |stage| Box::pin(search::elements(stage))),
    ("hybrid", |stage| Box::pin(search::hybrid(stage))),
];

/// The settings of the checks.
#[must_use]
pub struct Suite {
    skipped: Vec<(String, String)>,
    adapt: Arc<dyn Fn(Field) -> Field + Send + Sync>,
    patience: Duration,
    batch: usize,
    key_of: Option<keyed::KeyOf>,
}

impl Default for Suite {
    fn default() -> Self {
        Self::new()
    }
}

impl Suite {
    /// All checks.
    pub fn new() -> Self {
        Self {
            skipped: Vec::new(),
            adapt: Arc::new(|field| field),
            patience: Duration::ZERO,
            batch: 1100,
            key_of: None,
        }
    }

    /// Leaves out a check, with the reason. The report shows it.
    pub fn skip(mut self, check: impl Into<String>, reason: impl Into<String>) -> Self {
        self.skipped.push((check.into(), reason.into()));
        self
    }

    /// Changes each field of the definitions, for example to set the index that the store needs. An option for vectors is only for a field
    /// with [`Field::as_vector`].
    pub fn adapt(mut self, change: impl Fn(Field) -> Field + Send + Sync + 'static) -> Self {
        self.adapt = Arc::new(change);
        self
    }

    /// Asks again for this time when an answer is not the expected one. For a service that shows a written record a little later.
    pub fn patience(mut self, time: Duration) -> Self {
        self.patience = time;
        self
    }

    /// Sets the number of records of the big batch. It should be more than one request of the service takes. Without it: 1100.
    pub fn batch(mut self, count: usize) -> Self {
        self.batch = count;
        self
    }

    /// Changes the text keys of the checks, for a store that takes only some texts. A key that gives `None` goes to the store as it is:
    /// then the store must refuse it. The new keys must have the same order as the old ones.
    pub fn text_keys(
        mut self,
        change: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.key_of = Some(Arc::new(change));
        self
    }

    /// Runs the checks one after the other.
    pub async fn run(&self, store: &dyn VectorStore) -> Report {
        match &self.key_of {
            Some(change) => {
                let store = keyed::KeyedStore::new(store, Arc::clone(change));
                self.run_checks(&store).await
            }
            None => self.run_checks(store).await,
        }
    }

    async fn run_checks(&self, store: &dyn VectorStore) -> Report {
        let mut report = Report::default();
        for (name, _) in &self.skipped {
            if !CHECKS.iter().any(|(known, _)| known == name) {
                let text = "There is no check with this name to skip.".to_owned();
                report.add(name, Outcome::Failed(text));
            }
        }
        for (name, check) in CHECKS {
            if let Some((_, reason)) = self.skipped.iter().find(|(skipped, _)| skipped == name) {
                report.add(name, Outcome::Skipped(reason.clone()));
                continue;
            }
            let stage = Stage::new(store, self);
            let result = check(&stage).await;
            stage.clean().await;
            report.add(
                name,
                match result {
                    Ok(()) => Outcome::Passed,
                    Err(Failure::Wrong(text)) => Outcome::Failed(text),
                    Err(Failure::NotThere(text)) => Outcome::Skipped(text),
                },
            );
            report.notes.extend(stage.into_notes());
        }
        report
    }
}
