//! Code on edges: conditions and selections. Each one has a name, because the name is a part of the graph.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::executor::{BoxError, to_result};
use crate::{DataValue, WorkflowData};

type Test = Arc<dyn Fn(DataValue) -> BoxFuture<'static, Result<bool>> + Send + Sync>;
type Choose =
    Arc<dyn Fn(DataValue, Vec<String>) -> BoxFuture<'static, Result<Vec<String>>> + Send + Sync>;

/// Decides if a message goes along an edge.
///
/// The name is a part of the graph. A checkpoint fits only a graph with the same names, so change the name when the meaning
/// changes. A condition for a type is false for a message of another type.
#[derive(Clone)]
pub struct Condition {
    name: Arc<str>,
    test: Test,
}

impl Condition {
    /// A condition that looks at the message.
    pub fn new<T: WorkflowData>(
        name: impl Into<Arc<str>>,
        test: impl Fn(&T) -> bool + Send + Sync + 'static,
    ) -> Self {
        let test = move |data: DataValue| {
            let answer = match data.downcast_ref::<T>() {
                Some(value) => test(value),
                None => data.get::<T>().is_some_and(|value| test(&value)),
            };
            Ok(answer)
        };
        Self {
            name: name.into(),
            test: Arc::new(move |data| Box::pin(std::future::ready(test(data)))),
        }
    }

    /// A condition that waits for something or that can fail.
    pub fn future<T, F, R>(name: impl Into<Arc<str>>, test: F) -> Self
    where
        T: WorkflowData,
        F: Fn(T) -> R + Send + Sync + 'static,
        R: Future<Output = Result<bool, BoxError>> + Send + 'static,
    {
        Self {
            name: name.into(),
            test: Arc::new(move |data| match data.get::<T>() {
                Some(value) => {
                    let answer = test(value);
                    Box::pin(async move { to_result(answer.await) })
                }
                None => Box::pin(std::future::ready(Ok(false))),
            }),
        }
    }

    /// True for each message that a handler for this type can take.
    #[must_use]
    pub fn takes<T: WorkflowData>() -> Self {
        Self::on_type::<T>("is", true)
    }

    /// True for each message that a handler for this type cannot take.
    #[must_use]
    pub fn refuses<T: WorkflowData>() -> Self {
        Self::on_type::<T>("is not", false)
    }

    fn on_type<T: WorkflowData>(word: &str, wanted: bool) -> Self {
        let test = move |data: DataValue| -> BoxFuture<'static, Result<bool>> {
            Box::pin(std::future::ready(Ok(data.is::<T>() == wanted)))
        };
        Self {
            name: format!("{word} {}", T::data_type()).into(),
            test: Arc::new(test),
        }
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Asks the condition.
    ///
    /// # Errors
    ///
    /// The code of the condition failed.
    pub async fn is_true(&self, data: &DataValue) -> Result<bool> {
        (self.test)(data.clone()).await
    }
}

impl fmt::Debug for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Condition").field(&self.name).finish()
    }
}

/// Chooses the targets of a fan-out for one message.
#[derive(Clone)]
pub struct Selection {
    name: Arc<str>,
    choose: Choose,
}

impl Selection {
    /// A selection that looks at the message and at the ids of all targets.
    pub fn new<T: WorkflowData>(
        name: impl Into<Arc<str>>,
        choose: impl Fn(&T, &[String]) -> Vec<String> + Send + Sync + 'static,
    ) -> Self {
        let choose = Arc::new(choose);
        Self::future(name, move |value: T, targets: Vec<String>| {
            let chosen = choose(&value, &targets);
            std::future::ready(Ok(chosen))
        })
    }

    /// A selection that waits for something or that can fail.
    pub fn future<T, F, R>(name: impl Into<Arc<str>>, choose: F) -> Self
    where
        T: WorkflowData,
        F: Fn(T, Vec<String>) -> R + Send + Sync + 'static,
        R: Future<Output = Result<Vec<String>, BoxError>> + Send + 'static,
    {
        let name = name.into();
        let own_name = Arc::clone(&name);
        Self {
            name,
            choose: Arc::new(move |data, targets| {
                if let Some(value) = data.get::<T>() {
                    let chosen = choose(value, targets);
                    return Box::pin(async move { to_result(chosen.await) });
                }
                let (found, wanted) = (data.data_type(), T::data_type());
                let text = format!("Selection '{own_name}' reads {wanted}, not {found}");
                let error = Error::new(ErrorKind::InvalidType, text);
                Box::pin(std::future::ready(Err(error)))
            }),
        }
    }

    /// All targets when the condition is true, and no target when it is false.
    #[must_use]
    pub fn all_when(condition: Condition) -> Self {
        Self {
            name: Arc::clone(&condition.name),
            choose: Arc::new(move |data, targets| {
                let answer = (condition.test)(data);
                Box::pin(async move { Ok(if answer.await? { targets } else { Vec::new() }) })
            }),
        }
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The chosen targets, each one once, in the order of the choice.
    ///
    /// # Errors
    ///
    /// The code of the selection failed, or it chose something that is no target.
    pub async fn choose(&self, data: &DataValue, targets: &[String]) -> Result<Vec<String>> {
        let chosen = (self.choose)(data.clone(), targets.to_vec()).await?;
        let known: HashSet<&String> = targets.iter().collect();
        if chosen.iter().any(|one| !known.contains(one)) {
            let text = format!(
                "Invalid selection result: {}. Expected selections to be a subset of valid target executor IDs: {}.",
                super::list(&chosen),
                super::list(targets)
            );
            return Err(Error::new(ErrorKind::Workflow, text));
        }
        let mut seen = HashSet::new();
        let unique = chosen.into_iter().filter(|one| seen.insert(one.clone()));
        Ok(unique.collect())
    }
}

impl fmt::Debug for Selection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Selection").field(&self.name).finish()
    }
}
