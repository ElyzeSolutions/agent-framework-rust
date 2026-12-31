//! The list in the state of the session.

use std::future::ready;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Session};
use serde_json::Value;

use super::{TodoList, TodoStore};
use crate::state::type_name;

/// Keeps the list in the state of the session, under the id of the provider. Other values under this id stay.
#[derive(Debug, Clone, Copy, Default)]
pub struct TodoSessionStore;

impl TodoSessionStore {
    fn read(session: &Session, source_id: &str) -> Result<TodoList> {
        let look = |state: Option<&Value>| match state {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Object(state)) => {
                let place = format!("Session state for source_id '{source_id}'");
                TodoList::from_json(state, &place, "session todo state").map(Some)
            }
            Some(other) => Err(wrong(source_id, other)),
        };
        if let Some(list) = session.read(source_id, look)?? {
            return Ok(list);
        }
        // A program sees that the provider was here, also when there is no task. A list that came since then stays.
        session.update(source_id, |state: &mut Value| {
            if state.is_null() {
                *state = Value::Object(JsonMap::new());
            }
        })?;
        Ok(TodoList::default())
    }

    fn write(session: &Session, source_id: &str, list: &TodoList) -> Result<()> {
        let (items, next_id) = list.to_json()?;
        session.update(source_id, |state: &mut Value| {
            if state.is_null() {
                *state = Value::Object(JsonMap::new());
            }
            let Some(fields) = state.as_object_mut() else {
                return Err(wrong(source_id, state));
            };
            fields.insert("items".to_owned(), items);
            fields.insert("next_id".to_owned(), next_id);
            Ok(())
        })?
    }
}

fn wrong(source_id: &str, state: &Value) -> Error {
    let got = type_name(state);
    let text = format!("Session state for source_id '{source_id}' must be a dict; got {got}.");
    Error::new(ErrorKind::Storage, text)
}

impl TodoStore for TodoSessionStore {
    fn load<'a>(
        &'a self,
        session: &'a Session,
        source_id: &'a str,
    ) -> BoxFuture<'a, Result<TodoList>> {
        Box::pin(ready(Self::read(session, source_id)))
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        source_id: &'a str,
        list: TodoList,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(ready(Self::write(session, source_id, &list)))
    }
}
