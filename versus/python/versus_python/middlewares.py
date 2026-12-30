"""The named middlewares and context providers."""

import asyncio
from collections.abc import Awaitable, Callable
from typing import Any

from agent_framework import (
    AgentContext,
    AgentMiddleware,
    AgentResponse,
    AgentResponseUpdate,
    ChatContext,
    ChatMiddleware,
    Content,
    ContextProvider,
    FunctionInvocationContext,
    FunctionMiddleware,
    Message,
    MiddlewareFailure,
    MiddlewareTermination,
    ResponseStream,
)

from .messages import read_messages
from .tools import ToolLog, build_tool

Next = Callable[[], Awaitable[None]]


class RepairArguments(FunctionMiddleware):
    def __init__(self, tool: str, arguments: dict[str, Any]) -> None:
        self.tool, self.arguments = tool, arguments

    async def process(self, context: FunctionInvocationContext, call_next: Next) -> None:
        if context.function.name == self.tool:
            context.arguments = {**dict(context.arguments), **self.arguments}
        await call_next()


class Terminate(FunctionMiddleware):
    def __init__(self, tool: str, after_the_tool: bool = False, result: str | None = None) -> None:
        self.tool, self.after_the_tool, self.result = tool, after_the_tool, result

    async def process(self, context: FunctionInvocationContext, call_next: Next) -> None:
        if context.function.name != self.tool:
            await call_next()
            return
        if self.after_the_tool:
            await call_next()
        if self.result is not None:
            context.result = self.result
        raise MiddlewareTermination("The scenario ends the run.")


class Fail(FunctionMiddleware):
    def __init__(self, tool: str, message: str, fail_the_run: bool = False, delay_ms: int = 0) -> None:
        self.tool, self.message, self.fail_the_run, self.delay_ms = tool, message, fail_the_run, delay_ms

    async def process(self, context: FunctionInvocationContext, call_next: Next) -> None:
        if context.function.name == self.tool:
            await asyncio.sleep(self.delay_ms / 1000)
            raise MiddlewareFailure(self.message) if self.fail_the_run else RuntimeError(self.message)
        await call_next()


class ReplaceResult(FunctionMiddleware):
    def __init__(self, tool: str, result: str) -> None:
        self.tool, self.result = tool, result

    async def process(self, context: FunctionInvocationContext, call_next: Next) -> None:
        await call_next()
        if context.function.name == self.tool:
            context.result = self.result


class AnswerForTool(FunctionMiddleware):
    def __init__(self, tool: str, result: str) -> None:
        self.tool, self.result = tool, result

    async def process(self, context: FunctionInvocationContext, call_next: Next) -> None:
        if context.function.name == self.tool:
            context.result = self.result
        else:
            await call_next()


class AddToEachRequest(ChatMiddleware):
    def __init__(self, text: str) -> None:
        self.text = text

    async def process(self, context: ChatContext, call_next: Next) -> None:
        context.messages = [*context.messages, Message(role="user", contents=[self.text])]
        await call_next()


def upper_case(contents: list[Content]) -> None:
    for content in contents:
        if content.type == "text" and content.text:
            content.text = content.text.upper()


def upper_case_update(update: Any) -> Any:
    upper_case(update.contents)
    return update


class UpperCaseText(ChatMiddleware):
    async def process(self, context: ChatContext, call_next: Next) -> None:
        if context.stream:
            context.stream_update_transforms.append(upper_case_update)
        await call_next()
        if not context.stream and context.result is not None:
            for message in context.result.messages:
                upper_case(message.contents)


class UpperCaseAnswer(AgentMiddleware):
    async def process(self, context: AgentContext, call_next: Next) -> None:
        if context.stream:
            context.stream_update_transforms.append(upper_case_update)
        await call_next()
        if not context.stream and context.result is not None:
            for message in context.result.messages:
                upper_case(message.contents)


class AnswerForAgent(AgentMiddleware):
    def __init__(self, text: str) -> None:
        self.text = text

    async def process(self, context: AgentContext, call_next: Next) -> None:
        if not context.stream:
            context.result = AgentResponse(messages=[Message(role="assistant", contents=[self.text])])
            return

        async def updates() -> Any:
            yield AgentResponseUpdate(role="assistant", contents=[Content.from_text(self.text)])

        context.result = ResponseStream(updates(), finalizer=AgentResponse.from_updates)


class TerminateAgent(AgentMiddleware):
    async def process(self, context: AgentContext, call_next: Next) -> None:
        raise MiddlewareTermination("The scenario ends the run.")


MIDDLEWARES: dict[str, Callable[..., Any]] = {
    "repair_arguments": RepairArguments,
    "terminate": Terminate,
    "fail": Fail,
    "replace_result": ReplaceResult,
    "answer_for_tool": AnswerForTool,
    "add_to_each_request": AddToEachRequest,
    "upper_case_text": UpperCaseText,
    "upper_case_answer": UpperCaseAnswer,
    "answer_for_agent": AnswerForAgent,
    "terminate_agent": TerminateAgent,
}


def build_middleware(spec: dict[str, Any]) -> Any:
    settings = {key: value for key, value in spec.items() if key != "kind"}
    return MIDDLEWARES[spec["kind"]](**settings)


class ScriptedContext(ContextProvider):
    """Adds fixed instructions, messages or tools before each run."""

    def __init__(self, source_id: str, spec: dict[str, Any], log: ToolLog) -> None:
        super().__init__(source_id)
        self.spec, self.log = spec, log

    async def before_run(self, *, agent: Any, session: Any, context: Any, state: dict[str, Any]) -> None:
        match self.spec["kind"]:
            case "instructions":
                context.extend_instructions(self.source_id, self.spec["text"])
            case "messages":
                context.extend_messages(self.source_id, read_messages(self.spec["messages"]))
            case "tools":
                context.extend_tools(self.source_id, [build_tool(tool, self.log) for tool in self.spec["tools"]])
