//! The indexes of one service.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::store::http::Call;
use agent_framework_vectors::store::{RawCollection, VectorStore};
use agent_framework_vectors::{Definition, read_options};
use http::{Method, Uri};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::collection::SearchCollection;
use crate::connection::{SearchConnection, check_name, invalid, path};
use crate::index::{IndexOptions, Schema, capabilities};
use crate::version::Preview;

/// The indexes of one Azure AI Search service. A clone uses the same connection.
#[derive(Debug, Clone)]
pub struct AzureSearchStore {
    connection: SearchConnection,
    options: IndexOptions,
}

/// For an operation that has no options.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct None {}

pub(crate) fn no_options(options: &JsonMap) -> Result<()> {
    read_options::<None>(options).map(drop)
}

/// Which indexes to list. Each of them needs a preview version.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListOptions {
    search: Option<String>,
    search_type: Option<String>,
    page_size: Option<u32>,
}

impl AzureSearchStore {
    /// A store over a connection.
    #[must_use]
    pub fn new(connection: SearchConnection) -> Self {
        Self {
            connection,
            options: IndexOptions::new(),
        }
    }

    /// Sets how the collections that you open from now on make their index, or that their names are aliases.
    #[must_use]
    pub fn with_index_options(mut self, options: IndexOptions) -> Self {
        self.options = options;
        self
    }

    /// The index that [`Collection::ensure_exists`](agent_framework_vectors::Collection::ensure_exists) would make, in the form of the
    /// REST interface. It sends nothing.
    ///
    /// # Errors
    ///
    /// The service cannot have this index.
    pub fn index_definition(&self, name: &str, definition: &Definition) -> Result<Value> {
        check_name(name)?;
        let schema = Schema::new(definition, &self.options, self.connection.version())?;
        schema.index(name, definition, &self.options)
    }

    /// Makes an alias, or points it to another index. The index stays as it is.
    ///
    /// # Errors
    ///
    /// A name does not fit, or the service refuses.
    pub async fn create_or_update_alias(&self, alias: &str, index: &str) -> Result<()> {
        check_name(alias)?;
        check_name(index)?;
        let body = json!({ "name": alias, "indexes": [index] });
        Ok(self.connection.put(path("aliases", alias), body).await?)
    }

    /// Deletes an alias when it is there. Its index stays.
    ///
    /// # Errors
    ///
    /// The name does not fit, or the service refuses.
    pub async fn delete_alias(&self, alias: &str) -> Result<()> {
        check_name(alias)?;
        Ok(self.connection.delete(path("aliases", alias)).await?)
    }

    async fn names(&self, options: ListOptions) -> Result<Vec<String>> {
        let mut call = Call::new(Method::GET, "indexes").query("$select", "name");
        let is_plain = options.search.is_none()
            && options.search_type.is_none()
            && options.page_size.is_none();
        if !is_plain {
            self.connection.require(&[Preview::IndexListing])?;
        }
        if let Some(search) = options.search {
            call = call.query("search", search);
        }
        if let Some(search_type) = options.search_type {
            call = call.query("searchType", search_type);
        }
        if let Some(size) = options.page_size {
            call = call.query("pageSize", size);
        }
        let (mut names, mut followed) = (Vec::new(), HashSet::new());
        loop {
            let answer = self.connection.send(call).await?.body;
            let page = answer.get("value").and_then(Value::as_array);
            let name = |index: &Value| Some(index.get("name")?.as_str()?.to_owned());
            let page = page.and_then(|page| page.iter().map(name).collect::<Option<Vec<_>>>());
            names.extend(page.ok_or_else(|| invalid("has no list of indexes"))?);
            let Some(next) = answer.get("@odata.nextLink").and_then(Value::as_str) else {
                return Ok(names);
            };
            // The service would give the same pages forever.
            if !followed.insert(next.to_owned()) {
                return Err(invalid("repeats a page").into());
            }
            call = next_page(next)?;
        }
    }
}

/// Follows a link to the next page. Only its query is used: the credential never goes to another address.
fn next_page(link: &str) -> Result<Call> {
    let link: Uri = link
        .parse()
        .map_err(|error| invalid("has a wrong link to the next page").with_source(error))?;
    let query = link.query().unwrap_or_default().split('&');
    // The connection adds the version itself.
    let query: Vec<_> = query
        .filter(|part| !part.starts_with("api-version="))
        .collect();
    Ok(Call::new(
        Method::GET,
        format!("indexes?{}", query.join("&")),
    ))
}

impl VectorStore for AzureSearchStore {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        check_name(name)?;
        let schema = Schema::new(&definition, &self.options, self.connection.version())?;
        Ok(Arc::new(SearchCollection {
            connection: self.connection.clone(),
            name: name.to_owned(),
            definition,
            capabilities: capabilities(),
            schema,
            options: self.options.clone(),
        }))
    }

    fn list_collections<'a>(
        &'a self,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move { self.names(read_options(provider_options)?).await })
    }

    fn collection_exists<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            no_options(provider_options)?;
            check_name(name)?;
            let found = self.connection.read(path("indexes", name)).await?;
            Ok(found.is_some())
        })
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            check_name(name)?;
            Ok(self.connection.delete(path("indexes", name)).await?)
        })
    }
}
