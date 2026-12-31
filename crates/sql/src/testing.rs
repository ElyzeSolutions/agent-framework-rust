//! A database that only remembers what it was asked.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_types::Result;

use crate::database::{Database, Transaction};
use crate::statement::Statement;
use crate::value::{Row, SqlValue};

/// What happened, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A statement outside of a transaction.
    Query(Statement),
    /// A transaction started.
    Begin,
    /// A statement in a transaction.
    Step(Statement),
    /// A transaction kept its changes.
    Commit,
    /// A transaction took its changes back.
    Rollback,
    /// A transaction was dropped without an end.
    Dropped,
    /// The store closed the database.
    Close,
}

type Answer = Box<dyn Fn(&Statement) -> Result<Vec<Row>> + Send + Sync>;

/// A database without data. It keeps each statement, and a closure gives the rows.
#[derive(Clone)]
pub struct FakeDatabase {
    events: Arc<Mutex<Vec<Event>>>,
    answer: Arc<Answer>,
}

impl Default for FakeDatabase {
    fn default() -> Self {
        Self::new(|_| Ok(Vec::new()))
    }
}

fn lock(events: &Mutex<Vec<Event>>) -> MutexGuard<'_, Vec<Event>> {
    events.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeDatabase {
    /// A database with these answers.
    pub fn new(answer: impl Fn(&Statement) -> Result<Vec<Row>> + Send + Sync + 'static) -> Self {
        Self {
            events: Arc::default(),
            answer: Arc::new(Box::new(answer)),
        }
    }

    /// The same rows for each statement.
    #[must_use]
    pub fn with_rows(rows: Vec<Row>) -> Self {
        Self::new(move |_| Ok(rows.clone()))
    }

    /// What happened until now, in order.
    #[must_use]
    pub fn events(&self) -> Vec<Event> {
        lock(&self.events).clone()
    }

    /// The statements until now, in order.
    #[must_use]
    pub fn statements(&self) -> Vec<Statement> {
        let events = self.events().into_iter();
        events
            .filter_map(|event| match event {
                Event::Query(statement) | Event::Step(statement) => Some(statement),
                _ => None,
            })
            .collect()
    }

    /// The last statement. An empty one when there was none.
    #[must_use]
    pub fn last(&self) -> Statement {
        self.statements().pop().unwrap_or_default()
    }

    /// Forgets what happened.
    pub fn clear(&self) {
        lock(&self.events).clear();
    }

    fn add(&self, event: Event) {
        lock(&self.events).push(event);
    }
}

impl Database for FakeDatabase {
    fn query<'a>(&'a self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(async move {
            self.add(Event::Query(statement.clone()));
            (self.answer)(statement)
        })
    }

    fn begin(&self) -> BoxFuture<'_, Result<Box<dyn Transaction>>> {
        Box::pin(async move {
            self.add(Event::Begin);
            let transaction = FakeTransaction {
                database: self.clone(),
                is_open: true,
            };
            Ok(Box::new(transaction) as Box<dyn Transaction>)
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.add(Event::Close) })
    }
}

struct FakeTransaction {
    database: FakeDatabase,
    is_open: bool,
}

impl Drop for FakeTransaction {
    fn drop(&mut self) {
        if self.is_open {
            self.database.add(Event::Dropped);
        }
    }
}

impl Transaction for FakeTransaction {
    fn query<'a>(&'a mut self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(async move {
            self.database.add(Event::Step(statement.clone()));
            // A caller can stop here, as at a real database.
            tokio::task::yield_now().await;
            (self.database.answer)(statement)
        })
    }

    fn commit(mut self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async move {
            self.is_open = false;
            self.database.add(Event::Commit);
            Ok(())
        })
    }

    fn rollback(mut self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async move {
            self.is_open = false;
            self.database.add(Event::Rollback);
            Ok(())
        })
    }
}

/// The value of a parameter as a text, a number or a flag, to compare it in a test in one line.
impl PartialEq<&str> for SqlValue {
    fn eq(&self, other: &&str) -> bool {
        matches!(self, Self::Text(text) if text == other)
    }
}
