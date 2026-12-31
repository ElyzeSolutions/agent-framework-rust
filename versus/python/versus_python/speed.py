"""Does the work of a plan and says how much time and memory it needed. `versus-rust speed` starts it.

The plan comes on stdin, and the word of the command line is the address of the model server. `rust/src/speed/work.rs` does the same
work with the other framework.
"""

import asyncio
import json
import logging
import resource
import sys
import time
import warnings
from pathlib import Path
from typing import Any

from agent_framework import AgentSession, Content, Message
from openai import AsyncOpenAI

from .agent import build_agent
from .tools import ToolLog

QUESTION = "What is the weather in Bern?"


class Worker:
    """The agents of a plan. The second one takes over after a restart."""

    def __init__(self, plan: dict[str, Any], url: str) -> None:
        self.stream = plan["stream"]
        self.approve = plan["work"] == "approve"
        self.at_once = plan["at_once"]
        self.clients = [
            AsyncOpenAI(base_url=f"{url}/v1", api_key="test-key", max_retries=0, timeout=60) for _ in range(2)
        ]
        self.logs = [ToolLog(), ToolLog()]
        self.agent, self.after_restart = (
            build_agent(plan["agent"], client, log) for client, log in zip(self.clients, self.logs, strict=True)
        )
        stored = plan["work"]
        # The conversation that all runs share.
        self.session = AgentSession.from_dict(stored["same"]) if isinstance(stored, dict) else None

    async def many(self, until: float, most: int) -> tuple[int, float]:
        """Runs until the time or the number of runs is over. Returns the number and the sum of the times to the first text."""
        each = -(-most // self.at_once)
        ends = await asyncio.gather(*(self.one_after_the_other(until, each) for _ in range(self.at_once)))
        return sum(runs for runs, _ in ends), sum(first for _, first in ends)

    async def one_after_the_other(self, until: float, most: int) -> tuple[int, float]:
        runs, first = 0, 0.0
        while runs < most and time.perf_counter() < until:
            first += await self.once()
            runs += 1
        return runs, first

    async def once(self) -> float:
        start = time.perf_counter()
        for log in self.logs:
            log.begin_turn()
        session = self.session or self.agent.create_session()
        answer, first = await self.ask(self.agent, QUESTION, session, start)
        if self.approve:
            contents = [content for message in answer.messages for content in message.contents]
            requests = [content.to_dict() for content in contents if content.type == "function_approval_request"]
            session_json, requests = json.loads(json.dumps([session.to_dict(), requests]))
            session = AgentSession.from_dict(session_json)
            decisions = [Content.from_dict(request).to_function_approval_response(True) for request in requests]
            decision = Message(role="user", contents=decisions)
            answer, first = await self.ask(self.after_restart, decision, session, start)
        if not answer.text:
            raise RuntimeError("a run has no text")
        return first

    async def ask(self, agent: Any, question: Any, session: Any, start: float) -> tuple[Any, float]:
        if not self.stream:
            return await agent.run(question, session=session), 0.0
        first = 0.0
        stream = agent.run(question, stream=True, session=session)
        async for update in stream:
            if not first and update.text:
                first = time.perf_counter() - start
        return await stream.get_final_response(), first


async def work(plan: dict[str, Any], url: str) -> dict[str, Any]:
    worker = Worker(plan, url)
    await worker.many(time.perf_counter() + 600, plan["warm_up"])
    await worker.clients[0]._client.post(f"{url}/versus/start")
    start, cpu = time.perf_counter(), time.process_time()
    runs, first = await worker.many(start + plan["seconds"], plan["most_runs"])
    return {
        "runs": runs,
        "seconds": time.perf_counter() - start,
        "cpu_seconds": time.process_time() - cpu,
        "first_text_seconds": first / max(runs, 1) if plan["stream"] else None,
        "peak_mb": peak_mb(),
    }


def peak_mb() -> float | None:
    """The same source as in the Rust program: a file on Linux, and the system on macOS, which counts in bytes."""
    if sys.platform == "darwin":
        return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024 / 1024
    status = Path("/proc/self/status")
    if not status.exists():
        return None
    line = next(line for line in status.read_text().splitlines() if line.startswith("VmHWM:"))
    return int(line.split()[1]) / 1024


def main() -> None:
    warnings.simplefilter("ignore")
    logging.disable(logging.CRITICAL)
    print(json.dumps(asyncio.run(work(json.load(sys.stdin), sys.argv[1]))), flush=True)


main()
