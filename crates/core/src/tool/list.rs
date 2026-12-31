//! Lists of tools.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};

use super::Tool;

/// Something that gives tools: one tool, the JSON of a tool of the service, a list, or a tuple of such things.
///
/// Implement it for a bundle of tools. The answer is one flat list in the same order.
///
/// ```
/// use agent_framework_core::{IntoTools, Tool};
/// use serde_json::json;
///
/// struct Files;
///
/// impl IntoTools for Files {
///     fn into_tools(self) -> Vec<Tool> {
///         let schema = json!({"type": "object", "properties": {}});
///         vec![
///             Tool::declaration("read", "", schema.clone()),
///             Tool::declaration("write", "", schema),
///         ]
///     }
/// }
///
/// let ask = Tool::declaration("ask", "", json!({"type": "object"}));
/// assert_eq!((Files, ask).into_tools().len(), 3);
/// ```
pub trait IntoTools {
    /// All tools in their order. Nobody looks for equal names here, see [`join_tools`].
    fn into_tools(self) -> Vec<Tool>;
}

impl IntoTools for Tool {
    fn into_tools(self) -> Vec<Tool> {
        vec![self]
    }
}

impl IntoTools for &Tool {
    fn into_tools(self) -> Vec<Tool> {
        vec![self.clone()]
    }
}

/// A tool of the service.
impl IntoTools for JsonMap {
    fn into_tools(self) -> Vec<Tool> {
        vec![Tool::service(self)]
    }
}

impl<T: IntoTools> IntoTools for Option<T> {
    fn into_tools(self) -> Vec<Tool> {
        self.map_or_default(T::into_tools)
    }
}

impl<T: IntoTools> IntoTools for Vec<T> {
    fn into_tools(self) -> Vec<Tool> {
        self.into_iter().flat_map(T::into_tools).collect()
    }
}

impl<T: IntoTools, const N: usize> IntoTools for [T; N] {
    fn into_tools(self) -> Vec<Tool> {
        self.into_iter().flat_map(T::into_tools).collect()
    }
}

macro_rules! tuples {
    ($($($name:ident)*;)*) => {
        $(impl<$($name: IntoTools),*> IntoTools for ($($name,)*) {
            #[expect(non_snake_case, reason = "the names of the types are the names of the values too")]
            fn into_tools(self) -> Vec<Tool> {
                let ($($name,)*) = self;
                let mut tools = Vec::new();
                $(tools.extend($name.into_tools());)*
                tools
            }
        })*
    };
}

tuples! {
    A B;
    A B C;
    A B C D;
    A B C D E;
    A B C D E F;
    A B C D E F G;
    A B C D E F G H;
}

/// Adds the tools of `more` to `list`. The same tool two times is one tool.
///
/// # Errors
///
/// Two different tools have the same name, or the schema of a tool is not an object. Then `list` does not change.
pub fn join_tools(list: &mut Vec<Tool>, more: &[Tool]) -> Result<()> {
    let start = list.len();
    for tool in more {
        let name = tool.name();
        let is_known = list.iter().any(|known| known.is_same(tool));
        if !is_known && !name.is_empty() && list.iter().any(|known| known.name() == name) {
            list.truncate(start);
            let text = format!("Duplicate tool name '{name}'. Tool names must be unique.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        // No service takes such a request. Without a schema it is `null`.
        let schema = &*tool.spec().parameters;
        if !is_known && !schema.is_object() && !schema.is_null() {
            list.truncate(start);
            let text = format!("The schema of the tool '{name}' must be a JSON object.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        if !is_known {
            list.push(tool.clone());
        }
    }
    Ok(())
}

/// The tools of one run. A tool can add and remove tools: the model sees the change with its next call. The list of the caller and
/// other runs do not change.
#[derive(Debug, Clone, Default)]
pub struct LiveTools(Arc<Mutex<Vec<Tool>>>);

impl LiveTools {
    /// Starts with these tools.
    #[must_use]
    pub fn new(tools: Vec<Tool>) -> Self {
        Self(Arc::new(Mutex::new(tools)))
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Tool>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The tools now.
    #[must_use]
    pub fn snapshot(&self) -> Vec<Tool> {
        self.lock().clone()
    }

    /// Adds all tools, or none. New tools go to the end, so the prompt cache of the service stays valid.
    ///
    /// # Errors
    ///
    /// Another tool has one of the names.
    pub fn add(&self, tools: &[Tool]) -> Result<()> {
        join_tools(&mut self.lock(), tools)
    }

    /// Removes the tools with these names. A name that nobody has does nothing.
    pub fn remove(&self, names: &[&str]) {
        self.lock().retain(|tool| !names.contains(&tool.name()));
    }
}
