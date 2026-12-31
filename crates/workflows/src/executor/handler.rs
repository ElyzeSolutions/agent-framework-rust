//! Handlers without their types.

use std::any::TypeId;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, Result};

use super::scope::Scope;
use super::{Context, HandlerResult};
use crate::{Any, DataType, DataTypes, DataValue, WorkflowData};

type Run<Input> = Arc<dyn Fn(Input, Arc<Scope>) -> BoxFuture<'static, HandlerResult> + Send + Sync>;
type Check = Box<dyn Fn(&DataValue) -> bool + Send + Sync>;
type CheckAnswer = Box<dyn Fn(&DataValue, &DataValue) -> bool + Send + Sync>;

/// What a handler sends and yields, when only the run time knows it.
#[derive(Default)]
pub(super) struct Types {
    pub(super) sends: Vec<DataType>,
    pub(super) yields: Vec<DataType>,
}

/// A handler for messages of one type.
pub(super) struct Handler {
    pub(super) input: DataType,
    /// `None` when only the run time knows the type.
    pub(super) type_id: Option<TypeId>,
    accepts: Check,
    pub(super) sends: Vec<DataType>,
    pub(super) yields: Vec<DataType>,
    run: Run<DataValue>,
}

impl Handler {
    pub(super) fn new<M, S, Y, F, R>(handler: F) -> Self
    where
        M: WorkflowData,
        S: DataTypes,
        Y: DataTypes,
        F: Fn(M, Context<S, Y>) -> R + Send + Sync + 'static,
        R: Future<Output = HandlerResult> + Send + 'static,
    {
        Self {
            input: M::data_type(),
            type_id: Some(TypeId::of::<M>()),
            accepts: Box::new(DataValue::is::<M>),
            sends: S::data_types(),
            yields: Y::data_types(),
            run: Arc::new(move |data, scope| match data.get::<M>() {
                Some(message) => Box::pin(handler(message, Context::new(scope))),
                None => unreadable(&data, &M::data_type()),
            }),
        }
    }

    /// A handler whose types are known only at run time.
    pub(super) fn untyped<F, R>(
        input: DataType,
        types: &Types,
        accepts: impl Fn(&DataValue) -> bool + Send + Sync + 'static,
        handler: F,
    ) -> Self
    where
        F: Fn(DataValue, Context<Any, Any>) -> R + Send + Sync + 'static,
        R: Future<Output = HandlerResult> + Send + 'static,
    {
        Self {
            input,
            type_id: None,
            accepts: Box::new(accepts),
            sends: types.sends.clone(),
            yields: types.yields.clone(),
            run: Arc::new(move |data, scope| Box::pin(handler(data, Context::new(scope)))),
        }
    }

    pub(super) fn accepts(&self, data: &DataValue) -> bool {
        (self.accepts)(data)
    }

    pub(super) fn run(
        &self,
        data: DataValue,
        scope: Arc<Scope>,
    ) -> BoxFuture<'static, HandlerResult> {
        (self.run)(data, scope)
    }
}

/// A handler for the answers to one type of question.
pub(super) struct AnswerHandler {
    pub(super) question: DataType,
    pub(super) answer: DataType,
    pub(super) types: Option<(TypeId, TypeId)>,
    accepts: CheckAnswer,
    pub(super) sends: Vec<DataType>,
    pub(super) yields: Vec<DataType>,
    run: Run<(DataValue, DataValue)>,
}

impl AnswerHandler {
    pub(super) fn new<Q, A, S, Y, F, R>(handler: F) -> Self
    where
        Q: WorkflowData,
        A: WorkflowData,
        S: DataTypes,
        Y: DataTypes,
        F: Fn(Q, A, Context<S, Y>) -> R + Send + Sync + 'static,
        R: Future<Output = HandlerResult> + Send + 'static,
    {
        Self {
            question: Q::data_type(),
            answer: A::data_type(),
            types: Some((TypeId::of::<Q>(), TypeId::of::<A>())),
            accepts: Box::new(|question, answer| question.is::<Q>() && answer.is::<A>()),
            sends: S::data_types(),
            yields: Y::data_types(),
            run: Arc::new(move |(question, answer), scope| {
                let Some(question) = question.get::<Q>() else {
                    return unreadable(&question, &Q::data_type());
                };
                let Some(answer) = answer.get::<A>() else {
                    return unreadable(&answer, &A::data_type());
                };
                Box::pin(handler(question, answer, Context::new(scope)))
            }),
        }
    }

    /// A handler for all questions and answers that `accepts` takes.
    pub(super) fn untyped<F, R>(
        types: &Types,
        accepts: impl Fn(&DataValue, &DataValue) -> bool + Send + Sync + 'static,
        handler: F,
    ) -> Self
    where
        F: Fn(DataValue, DataValue, Context<Any, Any>) -> R + Send + Sync + 'static,
        R: Future<Output = HandlerResult> + Send + 'static,
    {
        Self {
            question: DataType::Any,
            answer: DataType::Any,
            types: None,
            accepts: Box::new(accepts),
            sends: types.sends.clone(),
            yields: types.yields.clone(),
            run: Arc::new(move |(question, answer), scope| {
                Box::pin(handler(question, answer, Context::new(scope)))
            }),
        }
    }

    pub(super) fn accepts(&self, question: &DataValue, answer: &DataValue) -> bool {
        (self.accepts)(question, answer)
    }

    pub(super) fn run(
        &self,
        question: DataValue,
        answer: DataValue,
        scope: Arc<Scope>,
    ) -> BoxFuture<'static, HandlerResult> {
        (self.run)((question, answer), scope)
    }
}

fn unreadable(data: &DataValue, target: &DataType) -> BoxFuture<'static, HandlerResult> {
    let message = format!(
        "A value of type {} cannot be read as {target}",
        data.data_type()
    );
    Box::pin(std::future::ready(Err(message.into())))
}

/// An error of the framework stays the same error. Each other error keeps its value inside.
pub(crate) fn to_error(error: Box<dyn std::error::Error + Send + Sync>) -> Error {
    match error.downcast::<Error>() {
        Ok(error) => *error,
        Err(error) => Error::other(error),
    }
}

pub(crate) fn to_result<T>(
    result: std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>,
) -> Result<T> {
    result.map_err(to_error)
}
