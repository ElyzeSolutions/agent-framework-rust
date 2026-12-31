"""Plays the turns of a scenario and writes down what a caller can see."""

import asyncio
import json
from typing import Any

from agent_framework import (
    AgentResponse,
    AgentSession,
    Content,
    Message,
    create_always_approve_tool_response,
    create_always_approve_tool_with_arguments_response,
)
from openai import AsyncOpenAI

from .agent import build_agent, build_workflow
from .errors import describe
from .messages import read_messages
from .telemetry import Telemetry
from .tools import ToolLog


def through_json(value: Any) -> Any:
    return json.loads(json.dumps(value))


class Conversation:
    def __init__(self, scenario: dict[str, Any], mode: str, url: str, telemetry: Telemetry) -> None:
        self.spec = scenario.get("agent", {})
        self.workflow = scenario.get("workflow")
        self.turns = scenario["turns"]
        self.mode = mode
        self.url = url
        self.telemetry = telemetry
        self.is_observed = scenario.get("telemetry") is not None
        telemetry.start(scenario.get("telemetry"))
        # The retries of the SDK would hide what the framework does after an error.
        self.openai = AsyncOpenAI(base_url=f"{url}/v1", api_key="test-key", max_retries=0, timeout=20)
        self.log = ToolLog()
        self.agent = self.build()
        with_session = self.spec.get("history", "none") != "none"
        self.session: AgentSession | None = self.agent.create_session() if with_session else None
        self.requests: list[Content] = []

    def build(self) -> Any:
        if self.workflow is not None:
            return build_workflow(self.workflow, self.openai, self.log)
        return build_agent(self.spec, self.openai, self.log)

    async def close(self) -> None:
        if self.spec.get("mcp"):
            await self.agent.__aexit__(None, None, None)
        await self.openai.close()

    async def play(self, index: int) -> dict[str, Any]:
        turn = self.turns[index]
        await self.openai._client.post(f"{self.url}/versus/turn/{index}")
        if turn.get("restart"):
            self.restart()
        self.log.begin_turn()
        outcome: dict[str, Any] = {}
        session = None if turn.get("without_session") else self.session
        arguments: dict[str, Any] = {"session": session}
        if self.workflow is None:
            arguments["options"] = turn.get("options") or None
        messages = self.build_input(turn)
        stop = turn.get("stop") or {}
        try:
            if turn.get("mode", self.mode) == "stream":
                await self.stream(messages, arguments, stop, outcome)
            else:
                await self.whole(messages, arguments, stop, outcome)
        except Exception as error:  # noqa: BLE001 - each error is a part of the result
            outcome["error"] = describe(error)
        outcome["tools"] = self.log.calls
        if self.session is not None:
            outcome["session"] = through_json(self.session.to_dict())
        if self.is_observed:
            outcome["telemetry"] = through_json(self.telemetry.take())
        return outcome

    def restart(self) -> None:
        self.agent = self.build()
        if self.session is not None:
            self.session = AgentSession.from_dict(through_json(self.session.to_dict()))
        self.requests = [Content.from_dict(through_json(request.to_dict())) for request in self.requests]

    def build_input(self, turn: dict[str, Any]) -> list[Message]:
        messages: list[Message] = []
        if results := turn.get("host_results"):
            contents = [Content.from_function_result(entry["call"], result=entry["result"]) for entry in results]
            messages.append(Message(role="tool", contents=contents))
        if approvals := turn.get("approvals"):
            messages.append(Message(role="user", contents=[self.decide(entry) for entry in approvals]))
        if (text := turn.get("input")) is not None:
            messages += read_messages(text)
        return messages

    def decide(self, entry: dict[str, Any]) -> Content:
        # A copy, because a change must not reach the request that the framework gave out.
        request = Content.from_dict(through_json(self.requests[entry["request"]].to_dict()))
        if (changed := entry.get("changed_arguments")) is not None:
            request.function_call.arguments = json.dumps(changed)
        if (forged := entry.get("forged_id")) is not None:
            request.id = forged
            request.function_call.id = forged
        match entry["decision"]:
            case "approve_tool_always":
                return create_always_approve_tool_response(request)
            case "approve_arguments_always":
                return create_always_approve_tool_with_arguments_response(request)
            case decision:
                return request.to_function_approval_response(decision == "approve")

    async def whole(self, messages: list[Message], arguments: Any, stop: Any, outcome: dict[str, Any]) -> None:
        run = asyncio.ensure_future(self.agent.run(messages, **arguments))
        self.log.on_start = lambda name: run.cancel() if name == stop.get("when_tool_starts") else None
        try:
            self.keep(await run, outcome)
        except asyncio.CancelledError:
            outcome["stopped"] = True

    async def stream(self, messages: list[Message], arguments: Any, stop: Any, outcome: dict[str, Any]) -> None:
        updates: list[Any] = []
        outcome["updates"] = updates
        stream = self.agent.run(messages, stream=True, **arguments)

        async def read() -> bool:
            try:
                async for update in stream:
                    updates.append(through_json(update.to_dict()))
                    if len(updates) == stop.get("after_updates"):
                        break
                else:
                    return True
            except asyncio.CancelledError:
                pass
            # The caller goes away. Closing must happen in the task that read the stream.
            await stream.close()
            return False

        reading = asyncio.ensure_future(read())
        self.log.on_start = lambda name: reading.cancel() if name == stop.get("when_tool_starts") else None
        if await reading:
            self.keep(await stream.get_final_response(), outcome)
        else:
            outcome["stopped"] = True

    def keep(self, response: Any, outcome: dict[str, Any]) -> None:
        if not isinstance(response, AgentResponse):
            return  # A run that ends before it starts gives `None`, or an empty list with a stream.
        outcome["response"] = through_json(response.to_dict())
        found = [content for message in response.messages for content in message.contents]
        self.requests += [content for content in found if content.type == "function_approval_request"]
        if (value := response.value) is not None:
            outcome["structured"] = through_json(value)
