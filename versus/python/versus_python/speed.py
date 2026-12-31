"""Talks for a long time and says how much time and memory it needed. `versus-rust speed` starts it.

The scenario comes on stdin. The words of the command line are the mode and the address of the model server.
"""

import asyncio
import json
import logging
import sys
import time
import warnings
from pathlib import Path
from typing import Any

from openai import AsyncOpenAI

from .agent import build_agent
from .tools import ToolLog


async def talk(scenario: dict[str, Any], mode: str, url: str) -> float:
    openai = AsyncOpenAI(base_url=f"{url}/v1", api_key="test-key", max_retries=0, timeout=20)
    agent = build_agent(scenario["agent"], openai, ToolLog())
    session = agent.create_session()
    start = time.perf_counter()
    for number, turn in enumerate(scenario["turns"]):
        await openai._client.post(f"{url}/versus/turn/{number}")
        if mode == "stream":
            stream = agent.run(turn["input"], stream=True, session=session)
            async for _ in stream:
                pass
            answer = await stream.get_final_response()
        else:
            answer = await agent.run(turn["input"], session=session)
        if not answer.text:
            raise RuntimeError(f"turn {number} has no text")
    seconds = time.perf_counter() - start
    await openai.close()
    return seconds


def peak_mb() -> float | None:
    """The same file as the one that the Rust program reads. Only Linux has it."""
    status = Path("/proc/self/status")
    if not status.exists():
        return None
    line = next(line for line in status.read_text().splitlines() if line.startswith("VmHWM:"))
    return int(line.split()[1]) / 1024


def main() -> None:
    warnings.simplefilter("ignore")
    logging.disable(logging.CRITICAL)
    mode, url = sys.argv[1:]
    seconds = asyncio.run(talk(json.load(sys.stdin), mode, url))
    cpu = time.process_time() if Path("/proc/self/stat").exists() else None
    print(json.dumps({"seconds": seconds, "cpu_seconds": cpu, "peak_mb": peak_mb()}))


main()
