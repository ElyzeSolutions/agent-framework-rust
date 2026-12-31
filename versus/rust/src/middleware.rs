//! The named middlewares and context providers.

use std::time::Duration;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, Error, ErrorKind, JsonMap, Message,
    Result,
};
use agent_framework_core::{
    AgentContext, AgentStream, BoxFuture, ChatContext, ContextProvider, Halt, MiddlewareSet, Tool,
    ToolCall, ToolError, Turn, from_fn,
};
use versus::{Context, Middleware};

use crate::Failure;
use crate::input::read_messages;
use crate::tools::{ToolLog, build};

/// Adds the middleware inside of the ones that are there.
pub(crate) fn add(set: MiddlewareSet, spec: &Middleware) -> MiddlewareSet {
    match spec.clone() {
        Middleware::RepairArguments { tool, arguments } => repair_arguments(set, tool, arguments),
        Middleware::Terminate {
            tool,
            after_the_tool,
            result,
        } => terminate(set, tool, after_the_tool, result),
        Middleware::Fail {
            tool,
            message,
            fail_the_run,
            delay_ms,
        } => fail(set, tool, message, fail_the_run, delay_ms),
        Middleware::ReplaceResult { tool, result } => replace_result(set, tool, result, true),
        Middleware::AnswerForTool { tool, result } => replace_result(set, tool, result, false),
        Middleware::AddToEachRequest { text } => {
            set.with_chat(from_fn(move |context: &mut ChatContext, next| {
                context.request.messages.push(Message::user(text.clone()));
                Box::pin(async move { next.run(context).await })
            }))
        }
        Middleware::UpperCaseText {} => upper_case_text(set),
        Middleware::UpperCaseAnswer {} => upper_case_answer(set),
        Middleware::AnswerForAgent { text } => {
            set.with_agent(from_fn(move |context: &mut AgentContext, _| {
                let answer = AgentResponse::new(vec![Message::assistant(text.clone())]);
                let updates = AgentResponse::to_updates;
                context.reply = Some(AgentStream::from_response_with(answer, updates));
                Box::pin(async { Ok(()) })
            }))
        }
        Middleware::TerminateAgent {} => set.with_agent(from_fn(|_: &mut AgentContext, _| {
            Box::pin(async { Err(Halt::Stop) })
        })),
    }
}

fn repair_arguments(set: MiddlewareSet, tool: String, arguments: JsonMap) -> MiddlewareSet {
    set.with_tool(from_fn(move |call: &mut ToolCall, next| {
        if call.tool().name() == tool {
            call.arguments.extend(arguments.clone());
        }
        Box::pin(async move { next.run(call).await })
    }))
}

fn terminate(
    set: MiddlewareSet,
    tool: String,
    after_the_tool: bool,
    result: Option<String>,
) -> MiddlewareSet {
    set.with_tool(from_fn(move |call: &mut ToolCall, next| {
        let is_meant = call.tool().name() == tool;
        let result = result.clone();
        Box::pin(async move {
            if !is_meant {
                return next.run(call).await;
            }
            if after_the_tool {
                next.run(call).await?;
            }
            if let Some(result) = result {
                call.output = Some(vec![Content::text(result)]);
            }
            Err(ToolError::EndRun(call.output.take()))
        })
    }))
}

fn fail(
    set: MiddlewareSet,
    tool: String,
    message: String,
    fail_the_run: bool,
    delay_ms: u64,
) -> MiddlewareSet {
    set.with_tool(from_fn(move |call: &mut ToolCall, next| {
        let is_meant = call.tool().name() == tool;
        let message = message.clone();
        Box::pin(async move {
            if !is_meant {
                return next.run(call).await;
            }
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            Err(if fail_the_run {
                ToolError::Abort(Error::new(ErrorKind::MiddlewareFailure, message))
            } else {
                ToolError::message(message)
            })
        })
    }))
}

fn replace_result(
    set: MiddlewareSet,
    tool: String,
    result: String,
    runs_the_tool: bool,
) -> MiddlewareSet {
    set.with_tool(from_fn(move |call: &mut ToolCall, next| {
        let is_meant = call.tool().name() == tool;
        let result = result.clone();
        Box::pin(async move {
            if !is_meant || runs_the_tool {
                next.run(call).await?;
            }
            if is_meant {
                call.output = Some(vec![Content::text(result)]);
            }
            Ok(())
        })
    }))
}

fn upper_case(contents: &mut [Content]) {
    for content in contents {
        if let ContentKind::Text(text) = &mut content.kind {
            text.text = text.text.to_uppercase();
        }
    }
}

fn upper_case_messages(messages: &mut [Message]) {
    for message in messages {
        upper_case(&mut message.contents);
    }
}

fn upper_case_text(set: MiddlewareSet) -> MiddlewareSet {
    set.with_chat(from_fn(|context: &mut ChatContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            context.change_reply(|reply| {
                reply
                    .map_updates(|mut update| {
                        upper_case(&mut update.contents);
                        update
                    })
                    .map_response(|mut answer| {
                        upper_case_messages(&mut answer.messages);
                        Ok(answer)
                    })
            });
            Ok(())
        })
    }))
}

fn upper_case_answer(set: MiddlewareSet) -> MiddlewareSet {
    set.with_agent(from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            context.change_reply(|reply| {
                reply
                    .map_updates(|mut update: AgentResponseUpdate| {
                        upper_case(&mut update.contents);
                        update
                    })
                    .map_response(|mut answer| {
                        upper_case_messages(&mut answer.messages);
                        Ok(answer)
                    })
            });
            Ok(())
        })
    }))
}

/// Adds fixed instructions, messages or tools before each run.
pub(crate) struct ScriptedContext {
    id: String,
    adds: Adds,
}

enum Adds {
    Instructions(String),
    Messages(Vec<Message>),
    Tools(Vec<Tool>),
}

impl ScriptedContext {
    pub(crate) fn new(place: usize, spec: &Context, log: &ToolLog) -> Result<Self, Failure> {
        Ok(Self {
            id: format!("context_{place}"),
            adds: match spec {
                Context::Instructions { text } => Adds::Instructions(text.clone()),
                Context::Messages { messages } => Adds::Messages(read_messages(messages)?),
                Context::Tools { tools } => {
                    let tools = tools.iter().map(|tool| build(tool, log));
                    Adds::Tools(tools.collect::<Result<_, _>>()?)
                }
            },
        })
    }
}

impl ContextProvider for ScriptedContext {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        match &self.adds {
            Adds::Instructions(text) => turn.add_instructions(text.as_str()),
            Adds::Messages(messages) => turn.add_messages(&self.id, messages.clone()),
            Adds::Tools(tools) => tools.iter().cloned().for_each(|tool| turn.add_tool(tool)),
        }
        Box::pin(std::future::ready(Ok(())))
    }
}
