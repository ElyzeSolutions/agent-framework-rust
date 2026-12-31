//! Around a run: `agent_startup`, `input`, `output` and `agent_shutdown`.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Error, Message, Result};
use agent_framework_core::{AgentContext, BoxFuture, Halt, Middleware, MiddlewareFuture, Next};
use agent_framework_engine::{HeldSaves, SaveGate};
use serde_json::Value;

use crate::block::error_of_run;
use crate::guard::{Check, guard};
use crate::run::{End, Run, Trail};
use crate::settings::Bundle;
use crate::wire::{input_to_wire, output_to_wire, tool_name, write_input, write_output};

pub(crate) struct AgentSeam(pub(crate) Arc<Bundle>);

impl Middleware<AgentContext> for AgentSeam {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            let (contract, is_host_owned) = self.0.open(&context.agent)?;
            // A check around the hooks still decides about each save.
            let outer_gate = context.request.values.get::<SaveGate>().cloned();
            let gate = outer_gate
                .clone()
                .map_or_else(SaveGate::new, SaveGate::inside);
            let run = Run {
                bundle: Arc::clone(&self.0),
                contract,
                is_host_owned,
                gate: gate.clone(),
                outer_gate,
            };
            let mut answer = Answer {
                trail: Trail::open(&run),
                saves: Some(gate.hold()?),
                seen: None,
                run,
            };
            let end = self.start(context, next, &answer.run).await;
            match (end, context.reply.take()) {
                (Err(Halt::Fail(error)), _) => Err(answer.fail(error).await.into()),
                (end, Some(reply)) => {
                    context.reply = Some(guard(reply, answer, AgentResponse::to_updates));
                    end
                }
                // Nothing goes out, so there is nothing to check.
                (end, None) => match answer.allow().await {
                    Ok(()) => end,
                    Err(error) => Err(answer.fail(error).await.into()),
                },
            }
        })
    }
}

impl AgentSeam {
    /// Shows the start and the input, and runs the rest with what the hooks made of them.
    async fn start(
        &self,
        context: &mut AgentContext,
        next: Next<'_, AgentContext>,
        run: &Run,
    ) -> Result<(), Halt> {
        if !run.is_host_owned {
            let tools = context.tools.iter().chain(&context.request.options.tools);
            let tools = tools.map(|tool| tool_name(tool).to_owned()).collect();
            let started = run.emit(|builder| {
                let mut event = builder.agent_startup(tools);
                if let (Some(Value::Object(agent)), Some(name)) =
                    (event.get_mut("agent"), &context.agent.name)
                {
                    agent.insert("name".to_owned(), Value::from(name.as_ref()));
                }
                event
            });
            started.await.map_err(Error::from)?;
        }
        let (content, role) = input_to_wire(&context.request.input);
        let changed = run
            .emit(|builder| builder.input(content, role))
            .await
            .map_err(Error::from)?;
        if let Some(changed) = changed {
            write_input(&mut context.request.input, &changed.before, &changed.after)?;
        }
        let values = context.request.values.clone();
        context.request.values = values.clone().with(run.clone()).with(run.gate.clone());
        let end = next.run(context).await;
        // Another try from outside is another run with its own session.
        context.request.values = values;
        end
    }
}

/// The answer of a run on its way to the caller.
struct Answer {
    run: Run,
    /// The saves that wait for the hooks. Without a yes they are forgotten.
    saves: Option<HeldSaves>,
    /// The messages that the hooks saw and the ones that they made of them.
    seen: Option<(Vec<Message>, Vec<Message>)>,
    trail: Trail,
}

impl Check<AgentResponse> for Answer {
    fn check(&mut self, mut answer: AgentResponse) -> BoxFuture<'_, Result<AgentResponse>> {
        Box::pin(async move {
            let content = output_to_wire(&answer.messages);
            let changed = self.run.emit(|builder| builder.output(content)).await?;
            if let Some(changed) = changed {
                let seen = answer.messages.clone();
                write_output(&mut answer, &changed.before, &changed.after)?;
                self.seen = Some((seen, answer.messages.clone()));
            }
            Ok(answer)
        })
    }

    fn allow(&mut self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            if let Some(mut saves) = self.saves.take() {
                match self.seen.take() {
                    Some((seen, allowed)) => saves.release_changed(&seen, allowed).await?,
                    None => saves.release().await?,
                }
            }
            self.trail.close(End::Completed).await;
            Ok(())
        })
    }

    fn fail(&mut self, error: Error) -> BoxFuture<'_, Error> {
        Box::pin(async move {
            self.saves = None;
            let error = if self.run.contract.is_enforced() {
                error_of_run(error)
            } else {
                error
            };
            self.trail.close(End::of(&error)).await;
            error
        })
    }
}
