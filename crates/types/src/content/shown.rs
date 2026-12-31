//! What a person sees of a call that waits for a yes.

use std::borrow::Cow;

use serde_json::Value;

use super::{Content, ContentKind};
use crate::JsonMap;

/// The property of an approval request with the names of the arguments that the program sets.
const FORCED: &str = "_forced_arguments";

/// What a person sees in place of the value of an argument that the program sets. The value itself can be private.
pub const SET_BY_THE_PROGRAM: &str = "set by the program";

/// The arguments of a call as a person must see them: one that the program sets has the text [`SET_BY_THE_PROGRAM`], also when nobody gave
/// a value for it.
#[must_use]
pub fn shown_arguments(
    mut arguments: JsonMap,
    forced: impl IntoIterator<Item: Into<String>>,
) -> JsonMap {
    let forced = forced.into_iter();
    arguments.extend(forced.map(|name| (name.into(), SET_BY_THE_PROGRAM.into())));
    arguments
}

impl Content {
    /// Names the arguments of the call in this approval request that the program sets when the call runs. The call stays as it is.
    #[must_use]
    pub fn with_forced_arguments<N: Into<String>>(
        mut self,
        names: impl IntoIterator<Item = N>,
    ) -> Self {
        let names: Vec<Value> = names.into_iter().map(|name| name.into().into()).collect();
        if !names.is_empty() {
            self.additional_properties
                .insert(FORCED.to_owned(), names.into());
        }
        self
    }

    /// The names of the arguments that the program sets when the call in this approval request runs. A value of the model or of a person
    /// for them does not count.
    pub fn forced_arguments(&self) -> impl Iterator<Item = &str> {
        let names = self.additional_properties.get(FORCED);
        let names = names.and_then(Value::as_array).into_iter().flatten();
        names.filter_map(Value::as_str)
    }

    /// The call in this approval request, as a person must see it. `None`: this part is not an approval request.
    ///
    /// The value of an argument that the program sets is the text [`SET_BY_THE_PROGRAM`], also when the model gave another one or none.
    /// So nobody approves a value that does not go out. This call is only for a screen: the one in the request stays the call that runs.
    #[must_use]
    pub fn shown_call(&self) -> Option<Cow<'_, Self>> {
        let call = &*self.as_approval_request()?.function_call;
        let mut forced = self.forced_arguments().peekable();
        if forced.peek().is_none() {
            return Some(Cow::Borrowed(call));
        }
        let mut shown = call.clone();
        // The provider's own form of the call has the value of the model.
        shown.raw.clear();
        let arguments = match &mut shown.kind {
            ContentKind::FunctionCall(call) => &mut call.arguments,
            ContentKind::McpCall(call) => &mut call.arguments,
            _ => return Some(Cow::Owned(shown)),
        };
        let all = arguments.as_ref().map_or_default(super::Arguments::to_map);
        *arguments = Some(shown_arguments(all, forced).into());
        Some(Cow::Owned(shown))
    }
}
