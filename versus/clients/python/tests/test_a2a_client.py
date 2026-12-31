"""The agent in `a2a` and a server that is made with the package of the A2A project."""

import asyncio
import json
import subprocess
import threading
import time

import pytest
import uvicorn
from a2a.helpers import new_data_part, new_task_from_user_message, new_text_message, new_text_part
from a2a.server.agent_execution import AgentExecutor
from a2a.server.request_handlers import DefaultRequestHandler
from a2a.server.routes import create_agent_card_routes, create_jsonrpc_routes, create_rest_routes
from a2a.server.tasks import InMemoryTaskStore, TaskUpdater
from a2a.types.a2a_pb2 import AgentCapabilities, AgentCard, AgentInterface
from starlette.applications import Starlette

BINDINGS = ["JSONRPC", "HTTP+JSON"]


class Guide(AgentExecutor):
    """The first word of the message says what it does."""

    async def execute(self, context, queue):
        word, _, rest = context.get_user_input().partition(" ")
        if word == "message":
            await queue.enqueue_event(new_text_message(rest, context_id=context.context_id))
            return
        task = context.current_task
        if task is None:
            task = new_task_from_user_message(context.message)
            await queue.enqueue_event(task)
        work = TaskUpdater(queue, task.id, task.context_id)
        await work.start_work()
        match word:
            case "parts":
                for number, part in enumerate(rest.split()):
                    await work.add_artifact(
                        [new_text_part(part + " ")], artifact_id="a", append=number > 0
                    )
            case "data":
                await work.add_artifact([new_data_part({"city": rest}), new_text_part("ok")])
            case "slow":
                await asyncio.sleep(0.4)
                await work.add_artifact([new_text_part(rest)])
            case "forever":
                await asyncio.sleep(3600)
            case "fail":
                await work.failed(work.new_agent_message([new_text_part("It broke")]))
                return
            case "ask":
                await work.requires_input(work.new_agent_message([new_text_part("Which city?")]))
                return
            case _:
                await work.add_artifact([new_text_part(f"You said: {word}")])
        await work.complete()

    async def cancel(self, context, queue):
        await TaskUpdater(queue, context.task_id, context.context_id).cancel()


@pytest.fixture(scope="module")
def guide():
    """The server, in a thread of its own."""
    config = uvicorn.Config(None, host="127.0.0.1", port=0, log_level="warning")
    socket = config.bind_socket()
    url = f"http://127.0.0.1:{socket.getsockname()[1]}"
    card = AgentCard(
        name="Guide",
        description="Knows the way",
        version="1.0.0",
        supported_interfaces=[
            AgentInterface(url=f"{url}/rpc", protocol_binding="JSONRPC", protocol_version="1.0"),
            AgentInterface(url=f"{url}/rest", protocol_binding="HTTP+JSON", protocol_version="1.0"),
        ],
        capabilities=AgentCapabilities(streaming=True),
        default_input_modes=["text/plain"],
        default_output_modes=["text/plain"],
    )
    handler = DefaultRequestHandler(Guide(), InMemoryTaskStore(), card)
    config.app = Starlette(
        routes=[
            *create_agent_card_routes(card),
            *create_jsonrpc_routes(handler, "/rpc"),
            *create_rest_routes(handler, path_prefix="/rest"),
        ]
    )
    server = uvicorn.Server(config)
    thread = threading.Thread(target=server.run, args=([socket],), daemon=True)
    thread.start()
    end = time.monotonic() + 10
    while not server.started:
        assert thread.is_alive() and time.monotonic() < end, "the server did not start"
        time.sleep(0.01)
    yield url
    server.should_exit = True
    server.force_exit = True
    thread.join(5)


@pytest.fixture(params=BINDINGS)
def ask(guide, program, request):
    def run(*turns) -> list[dict]:
        turns = [{"text": turn} if isinstance(turn, str) else turn for turn in turns]
        order = {"url": guide, "bindings": [request.param], "turns": turns}
        done = subprocess.run(
            [program, "ask", json.dumps(order)], capture_output=True, text=True, timeout=30
        )
        assert done.returncode == 0, done.stderr
        seen = json.loads(done.stdout)
        assert seen["name"] == "Guide"
        return seen["turns"]

    return run


@pytest.mark.parametrize("stream", [False, True])
def test_answers(ask, stream):
    message, parts, data = ask(
        *({"text": text, "stream": stream} for text in ("message Hello", "parts a b c", "data Bern"))
    )
    assert message["text"] == "Hello"
    assert parts["text"].split() == ["a", "b", "c"]
    assert "Bern" in json.dumps(data["contents"]) and "ok" in data["text"]
    if stream:
        assert [part for part in parts["updates"] if part] == ["a ", "b ", "c "]


@pytest.mark.parametrize("stream", [False, True])
def test_a_question(ask, stream):
    """The answer of the person goes to the task that asked."""
    asked, answered = ask({"text": "ask", "stream": stream}, {"text": "Bern", "stream": stream})
    assert "Which city?" in json.dumps(asked["contents"])
    assert "You said: Bern" in answered["text"]


@pytest.mark.parametrize("stream", [False, True])
def test_a_failure(ask, stream):
    [failed] = ask({"text": "fail", "stream": stream})
    assert "It broke" in failed["text"]


def test_a_long_task(ask):
    [answer] = ask({"text": "slow ready", "background": True})
    assert answer["polls"] > 0
    assert answer["text"] == "ready"


def test_cancel(ask):
    [ended] = ask({"text": "forever", "background": True, "cancel": True})
    assert ended["state"] == "TASK_STATE_CANCELED"
