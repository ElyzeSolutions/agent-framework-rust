//! One program in its process.

use agent_framework_core::BoxFuture;
use agent_framework_tools::sandbox::HostFailure;
use monty_pool::{Checkout, MountSpec, PoolError, ResumeValue, TurnEvent, on_print_sync};
use monty_types::{
    CallArgs, ExcType, IMPORT_CALL, IMPORT_STUBS_CALL, MontyException, MontyObject, NamedValues,
};
use tokio::time::sleep;

use super::super::output::Output;
use super::super::{Answer, CallAnswer, MontyError, MontySession, ResourceLimits, Step};
use super::values::{Budget, from_json};

/// A drop ends the process.
pub(super) struct Session {
    checkout: Checkout,
    output: Output,
    limits: ResourceLimits,
}

/// What to say to the interpreter.
enum Say {
    Resume(ResumeValue),
    Mounts,
    Results(Vec<(u32, ResumeValue)>),
}

impl Session {
    pub(super) fn new(checkout: Checkout, output: Output, limits: ResourceLimits) -> Self {
        Self {
            checkout,
            output,
            limits,
        }
    }

    /// Runs the code to its first question.
    pub(super) async fn start(
        &mut self,
        code: String,
        mounts: Vec<MountSpec>,
    ) -> Result<Step, MontyError> {
        let output = self.output.clone();
        let mut print = on_print_sync(move |_, text| output.write(text));
        let feed = (self.checkout).feed(code, NamedValues::new(), mounts, false, &mut print);
        let event = Box::pin(feed).await;
        // The process starts with the first code.
        let event = event.map_err(|error| match error {
            PoolError::Spawn(_) => MontyError::Unavailable(error.to_string()),
            error => self.failure(error),
        })?;
        self.settle(event).await
    }

    async fn say(&mut self, say: Say) -> Result<TurnEvent, MontyError> {
        let output = self.output.clone();
        let mut print = on_print_sync(move |_, text| output.write(text));
        let checkout = &mut self.checkout;
        let event = match say {
            Say::Resume(value) => checkout.resume(value, &mut print).await,
            Say::Results(results) => checkout.resume_futures(results, &mut print).await,
            Say::Mounts => match checkout.resume_from_mounts(&mut print).await {
                Ok(Some(event)) => Ok(event),
                // No mount has this path.
                Ok(None) => checkout.resume(ResumeValue::NotHandled, &mut print).await,
                Err(error) => Err(error),
            },
        };
        event.map_err(|error| self.failure(error))
    }

    /// Answers the questions that need nobody, and gives the first other one.
    async fn settle(&mut self, mut event: TurnEvent) -> Result<Step, MontyError> {
        loop {
            let say = match event {
                TurnEvent::Complete(value) => {
                    let value = Budget::default().json(value.as_ref());
                    return value.map(Step::Done).map_err(MontyError::Runtime);
                }
                TurnEvent::ResolveFutures {
                    pending_call_ids, ..
                } => return Ok(Step::Wait(pending_call_ids)),
                TurnEvent::NameLookup { name, .. } => return Ok(Step::Name(name)),
                TurnEvent::OsCall {
                    system_sleep: Some(time),
                    ..
                } => {
                    sleep(time).await;
                    Say::Resume(ResumeValue::Return(MontyObject::none()))
                }
                // There are no modules but the ones of the interpreter.
                TurnEvent::OsCall { function_name, .. } if function_name == IMPORT_CALL => {
                    Say::Resume(ResumeValue::NotFound)
                }
                TurnEvent::OsCall { function_name, .. } if function_name == IMPORT_STUBS_CALL => {
                    Say::Resume(ResumeValue::NotHandled)
                }
                TurnEvent::OsCall { function_name, .. } => {
                    return Ok(Step::System {
                        name: function_name,
                    });
                }
                // The code has no object of this program, so it cannot call a method of one.
                TurnEvent::FunctionCall {
                    object_id: Some(_), ..
                } => Say::Resume(ResumeValue::NotFound),
                TurnEvent::FunctionCall {
                    function_name,
                    args,
                    call_id,
                    ..
                } => match call(call_id, function_name, &args) {
                    Ok(step) => return Ok(step),
                    Err(text) => {
                        let error = exception(HostFailure::new("ValueError", text));
                        Say::Resume(ResumeValue::Error(error))
                    }
                },
            };
            event = self.say(say).await?;
        }
    }

    fn failure(&self, error: PoolError) -> MontyError {
        match error {
            PoolError::Typing(text) => MontyError::Typing(text),
            PoolError::Runtime(error) => {
                let is_time = error.exc_type() == ExcType::TimeoutError;
                let text = error.message().filter(|_| is_time).unwrap_or_default();
                let limit = if text.starts_with("feed time limit exceeded: ") {
                    self.limits.max_feed_duration
                } else if text.starts_with("turn time limit exceeded: ") {
                    self.limits.max_turn_duration
                } else {
                    None
                };
                limit.map_or_else(|| MontyError::Raised(error.summary()), MontyError::Timeout)
            }
            PoolError::Timeout { timeout } => {
                MontyError::Timeout(self.limits.max_feed_duration.unwrap_or(timeout))
            }
            error => MontyError::Runtime(error.to_string()),
        }
    }
}

impl MontySession for Session {
    fn resume(&mut self, answer: Answer) -> BoxFuture<'_, Result<Step, MontyError>> {
        Box::pin(async move {
            let say = match answer {
                Answer::Later => Say::Resume(ResumeValue::Future),
                Answer::Raise(failure) => Say::Resume(ResumeValue::Error(exception(failure))),
                Answer::FromMounts => Say::Mounts,
                Answer::Results(results) => {
                    let results = results.into_iter().map(|(id, answer)| (id, value(answer)));
                    Say::Results(results.collect())
                }
            };
            let event = self.say(say).await?;
            self.settle(event).await
        })
    }
}

fn call(id: u32, name: String, args: &CallArgs) -> Result<Step, String> {
    let mut budget = Budget::default();
    let positional = args.args().map(|value| budget.json(value));
    let positional = positional.collect::<Result<Vec<_>, _>>()?;
    let named = args.kwargs().map(|(name, value)| {
        let name = name.as_str().ok_or("keywords must be strings")?;
        Ok::<_, String>((name.to_owned(), budget.json(value)?))
    });
    Ok(Step::Call {
        id,
        name,
        kwargs: named.collect::<Result<_, _>>()?,
        args: positional,
    })
}

fn value(answer: CallAnswer) -> ResumeValue {
    let value = answer.and_then(|value| {
        from_json(value, 0).ok_or_else(|| {
            let text = "The result of the tool has too many levels.";
            HostFailure::new("ValueError", text)
        })
    });
    match value {
        Ok(value) => ResumeValue::Return(value),
        Err(failure) => ResumeValue::Error(exception(failure)),
    }
}

/// Python knows the usual kinds. Another one is a `RuntimeError` with the kind in its text.
fn exception(failure: HostFailure) -> MontyException {
    let HostFailure { kind, message, .. } = failure;
    match kind.parse::<ExcType>() {
        Ok(kind) => MontyException::new(kind, Some(message)),
        Err(_) => MontyException::new(ExcType::RuntimeError, Some(format!("{kind}: {message}"))),
    }
}
