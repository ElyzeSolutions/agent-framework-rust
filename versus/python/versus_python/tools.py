"""The scripted tools of a scenario."""

import asyncio
from collections import Counter
from collections.abc import Callable
from typing import Any

from agent_framework import (
    Content,
    FunctionInvocationContext,
    FunctionTool,
    enqueue_messages,
)


class ToolLog:
    """What the tools did in one turn, and how often each tool ran in the whole scenario.

    The log is the world outside the agent, so a restart does not reset it.
    """

    def __init__(self) -> None:
        self.calls: list[dict[str, Any]] = []
        self.started = Counter[str]()
        self.waiting: list[str] = []
        self.on_start: Callable[[str], None] | None = None

    def begin_turn(self) -> None:
        self.calls = []

    async def run(self, name: str, results: list[dict[str, Any]], context: Any, arguments: dict[str, Any]) -> Any:
        result = results[min(self.started[name], len(results) - 1)]
        self.started[name] += 1
        call = {"tool": name, "arguments": arguments, "outcome": "running"}
        if self.waiting:
            # Only tools with a delay are in this list. For the others the overlap is luck.
            call["while_waiting"] = list(self.waiting)
        self.calls.append(call)
        if self.on_start is not None:
            self.on_start(name)
        if delay := result.get("delay_ms"):
            self.waiting.append(name)
            try:
                await asyncio.sleep(delay / 1000)
            except asyncio.CancelledError:
                call["outcome"] = "cancelled"
                raise
            finally:
                self.waiting.remove(name)
        if (text := result.get("steer")) is not None:
            enqueue_messages(context.session, text)
        if (error := result.get("error")) is not None:
            call["outcome"] = "failed"
            raise RuntimeError(error)
        call["outcome"] = "returned"
        if (contents := result.get("contents")) is not None:
            return [Content.from_dict(content) for content in contents]
        return result.get("value")


def build_tool(spec: dict[str, Any], log: ToolLog) -> FunctionTool:
    name = spec["name"]
    results = spec.get("results") or [spec.get("result")]

    async def scripted(context: FunctionInvocationContext, **arguments: Any) -> Any:
        return await log.run(name, results, context, arguments)

    return FunctionTool(
        name=name,
        description=spec.get("description", ""),
        approval_mode=spec.get("approval"),
        max_invocations=spec.get("max_invocations"),
        max_invocation_exceptions=spec.get("max_invocation_exceptions"),
        func=None if spec.get("host_answers") else scripted,
        input_model=spec.get("parameters") or {"type": "object", "properties": {}},
    )
