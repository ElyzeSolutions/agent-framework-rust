//! A run whose answer is a value of a Rust type.

use std::future::IntoFuture;
use std::marker::PhantomData;

use agent_framework_types::{AgentResponse, Error, ErrorKind, Result};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{Agent, Run};
use crate::options::DATA;
use crate::{BoxFuture, JsonSchemaFormat, ResponseFormat};

/// A run that did not start yet, and that answers with a value of the type `T`. See [`Run::typed`].
#[must_use = "a run does nothing before `.await`"]
pub struct TypedRun<'a, A: ?Sized, T> {
    run: Run<'a, A>,
    format: JsonSchemaFormat,
    value: PhantomData<fn() -> T>,
}

/// The answer of a [`TypedRun`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TypedAnswer<T> {
    /// The value. It is missing when the answer has no text: the model refused, or a call waits for a person.
    pub value: Option<T>,
    /// The whole answer.
    pub answer: AgentResponse,
}

impl<'a, A: Agent + ?Sized> Run<'a, A> {
    /// Asks for an answer of this type, and reads it. The schema of the type takes the place of each other form of the answer.
    ///
    /// Services want an object. For another type, such as a list or a number, the request has an object with the one field `data`,
    /// and the value comes out of it again.
    ///
    /// ```no_run
    /// # use agent_framework_core::{Agent, AgentExt, types::Result};
    /// # async fn show(agent: &dyn Agent) -> Result<()> {
    /// let cities = agent.run("Three cities in Italy.").typed::<Vec<String>>().await?;
    /// println!("{:?}", cities.value);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The run fails, or the text of the answer does not have the form of the type. This error has the [`AgentResponse`] as a detail.
    pub fn typed<T: DeserializeOwned + schemars::JsonSchema>(self) -> TypedRun<'a, A, T> {
        TypedRun {
            run: self,
            format: JsonSchemaFormat::of::<T>(),
            value: PhantomData,
        }
    }
}

impl<A: Agent + ?Sized, T: DeserializeOwned + 'static> IntoFuture for TypedRun<'_, A, T> {
    type Output = Result<TypedAnswer<T>>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(mut self) -> Self::IntoFuture {
        let (format, is_wrapped) = self.format.in_object();
        self.run.request.options.response_format = Some(ResponseFormat::JsonSchema(format));
        let run = self.run.into_future();
        Box::pin(async move {
            let answer = run.await?;
            let value = if is_wrapped {
                from_data(&answer)
            } else {
                answer.parse()
            };
            match value {
                Ok(value) => Ok(TypedAnswer { value, answer }),
                Err(error) => Err(error.with_detail(answer)),
            }
        })
    }
}

/// Some models leave the object out. Then the whole JSON is the value.
fn from_data<T: DeserializeOwned>(answer: &AgentResponse) -> Result<Option<T>> {
    let Some(mut json) = answer.parse::<Value>()? else {
        return Ok(None);
    };
    let data = json.as_object_mut().and_then(|object| object.remove(DATA));
    let value = serde_json::from_value(data.unwrap_or(json));
    value.map(Some).map_err(|error| {
        let text = format!("Response text does not have the expected form: {error}");
        Error::new(ErrorKind::InvalidValue, text).with_source(error)
    })
}
