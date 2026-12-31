//! The tables of one database as a store.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::Definition;
use agent_framework_vectors::store::{RawCollection, VectorStore};

use crate::client::Client;
use crate::collection::SqlCollection;
use crate::database::Database;
use crate::dialect::{Dialect, no_options};
use crate::value::{Row, SqlValue};

/// The tables of one database as a store.
#[derive(Clone)]
pub struct SqlStore {
    client: Arc<Client>,
    dialect: Arc<dyn Dialect>,
}

impl SqlStore {
    /// A store that opened the database itself. [`close`](Self::close) closes it.
    pub fn new(dialect: impl Dialect, database: Arc<dyn Database>) -> Self {
        Self::open(dialect, database, false)
    }

    /// A store with a database of the program. The store never closes it.
    pub fn borrowed(dialect: impl Dialect, database: Arc<dyn Database>) -> Self {
        Self::open(dialect, database, true)
    }

    fn open(dialect: impl Dialect, database: Arc<dyn Database>, borrowed: bool) -> Self {
        Self {
            client: Arc::new(Client::new(dialect.name(), database, borrowed)),
            dialect: Arc::new(dialect),
        }
    }

    /// Ends the store: each later operation of it and of its collections is an error. Without it, the connections close when the last
    /// one of them is dropped.
    pub async fn close(&self) {
        self.client.close().await;
    }
}

impl VectorStore for SqlStore {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        let (client, dialect) = (Arc::clone(&self.client), Arc::clone(&self.dialect));
        let collection = SqlCollection::new(client, dialect, name, definition)?;
        Ok(Arc::new(collection))
    }

    fn list_collections<'a>(
        &'a self,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let rows = self.client.query(&self.dialect.list_tables()).await?;
            let name = |row: Row| match row.into_iter().next() {
                Some(SqlValue::Text(name)) => Ok(name),
                _ => Err(Error::new(
                    ErrorKind::IntegrationInvalidResponse,
                    format!("{} returned an invalid table name.", self.dialect.name()),
                )),
            };
            rows.into_iter().map(name).collect()
        })
    }

    fn collection_exists<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let rows = self.client.query(&self.dialect.find_table(name)).await?;
            Ok(!rows.is_empty())
        })
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let statement = self.dialect.drop_table(&self.dialect.table(name)?);
            self.client.query(&statement).await.map(drop)
        })
    }
}

/// Makes the type of one store around a [`SqlStore`].
///
/// ```ignore
/// sql_store! {
///     /// The tables of one schema.
///     pub struct ExampleStore;
/// }
/// ```
#[macro_export]
macro_rules! sql_store {
    ($(#[$doc:meta])* pub struct $name:ident;) => {
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name($crate::SqlStore);

        impl $name {
            /// Ends the store: each later operation of it and of its collections is an error. A database of the program stays open.
            ///
            /// It is not needed. The connections also close when the last clone of the store and its last collection are dropped.
            pub async fn close(&self) {
                self.0.close().await;
            }
        }

        impl $crate::macros::VectorStore for $name {
            fn collection(
                &self,
                name: &str,
                definition: ::std::sync::Arc<$crate::macros::Definition>,
            ) -> $crate::macros::Result<::std::sync::Arc<dyn $crate::macros::RawCollection>> {
                self.0.collection(name, definition)
            }

            fn list_collections<'a>(
                &'a self,
                provider_options: &'a $crate::macros::JsonMap,
            ) -> $crate::macros::BoxFuture<'a, $crate::macros::Result<Vec<String>>> {
                self.0.list_collections(provider_options)
            }

            fn collection_exists<'a>(
                &'a self,
                name: &'a str,
                provider_options: &'a $crate::macros::JsonMap,
            ) -> $crate::macros::BoxFuture<'a, $crate::macros::Result<bool>> {
                self.0.collection_exists(name, provider_options)
            }

            fn delete_collection<'a>(
                &'a self,
                name: &'a str,
                provider_options: &'a $crate::macros::JsonMap,
            ) -> $crate::macros::BoxFuture<'a, $crate::macros::Result<()>> {
                self.0.delete_collection(name, provider_options)
            }
        }
    };
}
