//! The components that a surface can use.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

/// Schemas of components by their names.
#[derive(Debug, Clone, Default)]
pub(super) struct Catalog(JsonMap);

impl Catalog {
    /// Reads a catalog. Its `components` are an object with a schema for each name, or a list of objects with a `name`.
    ///
    /// A catalog without components gives nothing. An empty object is a catalog that allows no component.
    pub(super) fn read(catalog: &JsonMap) -> Option<Self> {
        match catalog.get("components")? {
            Value::Object(components) => Some(Self(components.clone())),
            Value::Array(components) => {
                let named = components.iter().filter_map(|component| {
                    let name = component.get("name")?.as_str()?;
                    (!name.is_empty()).then(|| (name.to_owned(), component.clone()))
                });
                Some(Self(named.collect())).filter(|catalog| !catalog.0.is_empty())
            }
            _ => None,
        }
    }

    pub(super) fn schema(&self, component: &str) -> Option<&Value> {
        self.0.get(component)
    }
}
