"""The protocol of a runner: one JSON object for each line, a question on stdin and its answer on stdout."""

import asyncio
import json
import logging
import sys
import traceback
import warnings
from typing import Any

from .conversation import Conversation
from .events import check
from .telemetry import Telemetry


async def answer(question: dict[str, Any], telemetry: Telemetry) -> dict[str, Any]:
    if "check" in question:
        return {"problems": check(question["check"])}
    run = question["run"]
    conversation = Conversation(run["scenario"], run["mode"], run["url"], telemetry)
    try:
        return {"turns": [await conversation.play(index) for index in range(len(run["scenario"]["turns"]))]}
    finally:
        await conversation.close()


async def main() -> None:
    # Only answers go to stdout. Warnings of the framework are not a part of the protocol.
    out, sys.stdout = sys.stdout, sys.stderr
    warnings.simplefilter("ignore")
    logging.disable(logging.CRITICAL)
    telemetry = Telemetry()
    for line in sys.stdin:
        try:
            reply = await answer(json.loads(line), telemetry)
        except Exception:  # noqa: BLE001 - the program that asked shows the reason
            reply = {"failed": traceback.format_exc()}
        print(json.dumps(reply), file=out, flush=True)


asyncio.run(main())
