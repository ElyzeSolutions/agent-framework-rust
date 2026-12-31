//! Around a model call: `pre_model_call` and `post_model_call`.

use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, Error, Message, Result};
use agent_framework_core::{
    BoxFuture, ChatContext, Halt, Middleware, MiddlewareFuture, Next, Tool, ToolRunner,
};
use agent_framework_engine::{HeldSaves, SaveGate};
use serde_json::{Value, json};

use crate::guard::{Check, guard};
use crate::run::Run;
use crate::settings::Bundle;
use crate::wire::{
    message_to_wire, response_to_wire, service_field, tool_name, usage_to_wire, write_request,
    write_response,
};

/// The model when neither the program nor the service names one. The contract wants a text.
const NO_MODEL: &str = "unknown";

pub(crate) struct ChatSeam(pub(crate) Arc<Bundle>);

impl Middleware<ChatContext> for ChatSeam {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            let run = Run::of(&context.request.call.values, &self.0, "chat")?.clone();
            let model = context.request.options.model.clone();
            let model = model.unwrap_or_else(|| NO_MODEL.to_owned());
            show_request(context, &run, &model).await?;

            // The save of this call waits for this answer. When the model asks for tools, it does not wait for `output`: what the
            // hooks allowed happened, also when the last answer does not go out.
            let own = context.metadata.get::<SaveGate>().cloned();
            let gate = own.clone().or_else(|| run.outer_gate.clone());
            let gate = gate.map_or_else(SaveGate::new, SaveGate::inside);
            let saves = gate.hold()?;
            context.metadata.typed_mut().insert(gate);
            let end = next.run(context).await;
            match own {
                Some(own) => context.metadata.typed_mut().insert(own),
                None => context.metadata.typed_mut().remove::<SaveGate>(),
            };
            if let Err(Halt::Fail(error)) = end {
                return Err(error.into());
            }
            let mut answer = Answer {
                run,
                model,
                saves: Some(saves),
                seen: None,
            };
            match context.reply.take() {
                Some(reply) => context.reply = Some(guard(reply, answer, ChatResponse::to_updates)),
                None => answer.allow().await?,
            }
            end
        })
    }
}

async fn show_request(context: &mut ChatContext, run: &Run, model: &str) -> Result<()> {
    let messages: Vec<Value> = context
        .request
        .messages
        .visible()
        .map(message_to_wire)
        .collect();
    let tools: Vec<Value> = context
        .request
        .options
        .tools
        .iter()
        .map(tool_to_wire)
        .collect();
    let changed = run.emit(|builder| {
        let mut event = builder.pre_model_call(model, messages);
        if !tools.is_empty() {
            event.insert("tools".to_owned(), Value::Array(tools));
        }
        event
    });
    if let Some(changed) = changed.await? {
        let before = changed.before.as_array().map_or_default(Vec::as_slice);
        write_request(&mut context.request.messages, before, &changed.after)?;
    }
    Ok(())
}

/// The name and the description, as the model reads them.
fn tool_to_wire(tool: &Tool) -> Value {
    let mut entry = json!({ "name": tool_name(tool) });
    let description = match tool.runner() {
        ToolRunner::Service(service) => service_field(service, "description"),
        _ => Some(tool.spec().description.as_str()),
    };
    if let (Some(description), Value::Object(entry)) =
        (description.filter(|text| !text.is_empty()), &mut entry)
    {
        entry.insert("description".to_owned(), Value::from(description));
    }
    entry
}

/// The answer of the model on its way to the run.
struct Answer {
    run: Run,
    model: String,
    saves: Option<HeldSaves>,
    seen: Option<(Vec<Message>, Vec<Message>)>,
}

impl Check<ChatResponse> for Answer {
    fn check(&mut self, mut answer: ChatResponse) -> BoxFuture<'_, Result<ChatResponse>> {
        Box::pin(async move {
            let wire = response_to_wire(&answer);
            let usage = usage_to_wire(answer.usage_details.as_ref());
            let model = answer.model.as_deref().unwrap_or(&self.model);
            let id = answer.response_id.clone();
            let changed = self.run.emit(|builder| {
                let mut event = builder.post_model_call(
                    model,
                    wire.content,
                    wire.tool_calls,
                    &wire.finish_reason,
                );
                event.extend(usage.map(|usage| ("usage".to_owned(), usage)));
                event.extend(id.map(|id| ("request_id".to_owned(), Value::from(id))));
                event
            });
            if let Some(changed) = changed.await? {
                let seen = answer.messages.clone();
                write_response(&mut answer, &changed.before, &changed.after)?;
                self.seen = Some((seen, answer.messages.clone()));
            }
            Ok(answer)
        })
    }

    fn allow(&mut self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let Some(mut saves) = self.saves.take() else {
                return Ok(());
            };
            if let Some((seen, allowed)) = self.seen.take() {
                saves.change(&seen, &allowed);
            }
            // The last text of the run waits for `output` too.
            saves.release_call(&self.run.gate).await
        })
    }

    fn fail(&mut self, error: Error) -> BoxFuture<'_, Error> {
        self.saves = None;
        Box::pin(std::future::ready(error))
    }
}
