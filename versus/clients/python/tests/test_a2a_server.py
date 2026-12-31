"""The client of the A2A project and the server in `a2a`."""

import anyio
import httpx
import pytest
from a2a.client import A2ACardResolver, ClientConfig, ClientFactory
from a2a.helpers import get_artifact_text, get_message_text, new_text_message
from a2a.types.a2a_pb2 import (
    CancelTaskRequest,
    GetTaskRequest,
    ListTasksRequest,
    Role,
    SendMessageRequest,
    SubscribeToTaskRequest,
    TaskState,
)
from a2a.utils.errors import A2AError

from test_responses import SECRETS

pytestmark = pytest.mark.anyio

BINDINGS = ["JSONRPC", "HTTP+JSON"]
DONE = TaskState.TASK_STATE_COMPLETED


@pytest.fixture
async def connect(url, person):
    async with anyio.create_task_group():
        opened = []

        async def make(binding, *, streaming=True, polling=False, name=person, path="/a2a"):
            http = httpx.AsyncClient(headers={"authorization": f"Bearer {name}"}, timeout=20)
            opened.append(http)
            card = await A2ACardResolver(http, url + path).get_agent_card()
            config = ClientConfig(
                httpx_client=http,
                streaming=streaming,
                polling=polling,
                supported_protocol_bindings=[binding],
            )
            return ClientFactory(config).create(card)

        yield make
        for http in opened:
            await http.aclose()


def request(text: str, **place) -> SendMessageRequest:
    return SendMessageRequest(message=new_text_message(text, role=Role.ROLE_USER, **place))


async def send(client, text: str, **place) -> list:
    return [event async for event in client.send_message(request(text, **place))]


def answer(task) -> str:
    # Each piece of a stream is a part, and the helper puts a line between parts when nobody says something else.
    return "".join(get_artifact_text(artifact, "") for artifact in task.artifacts)


async def test_the_card(url):
    async with httpx.AsyncClient() as http:
        card = await A2ACardResolver(http, f"{url}/a2a").get_agent_card()
    assert (card.name, card.description, card.version) == ("guide", "Knows the way", "1.0.0")
    assert card.capabilities.streaming
    assert [interface.protocol_binding for interface in card.supported_interfaces] == BINDINGS
    assert {interface.protocol_version for interface in card.supported_interfaces} == {"1.0"}


@pytest.mark.parametrize("binding", BINDINGS)
async def test_a_whole_answer(connect, binding):
    client = await connect(binding, streaming=False)
    [event] = await send(client, "weather Bern")
    assert event.HasField("task")
    assert event.task.status.state == DONE
    assert "Result: Sunny in Bern" in answer(event.task)


@pytest.mark.parametrize("binding", BINDINGS)
async def test_a_message_as_the_answer(connect, binding):
    for streaming in (False, True):
        client = await connect(binding, streaming=streaming, path="/a2a-messages")
        events = await send(client, "say Hello there")
        assert events[-1].HasField("message")
        assert get_message_text(events[-1].message) == "Hello there"
        assert events[-1].message.role == Role.ROLE_AGENT


@pytest.mark.parametrize("binding", BINDINGS)
async def test_a_stream(connect, binding):
    client = await connect(binding)
    events = await send(client, "say Hello there")
    states = [event.status_update.status.state for event in events if event.HasField("status_update")]
    assert states[-1] == DONE
    assert TaskState.TASK_STATE_WORKING in states
    parts = [event.artifact_update for event in events if event.HasField("artifact_update")]
    assert len(parts) > 1
    assert "".join(get_artifact_text(part.artifact) for part in parts) == "Hello there"
    assert len({part.artifact.artifact_id for part in parts}) == 1
    # What the reader puts together is what the server keeps.
    task = await client.get_task(GetTaskRequest(id=parts[0].task_id))
    assert (task.status.state, answer(task)) == (DONE, "Hello there")


@pytest.mark.parametrize("binding", BINDINGS)
async def test_a_conversation(connect, binding):
    client = await connect(binding, streaming=False)
    [first] = await send(client, "say one")
    [second] = await send(client, "history", context_id=first.task.context_id)
    assert second.task.context_id == first.task.context_id
    assert second.task.id != first.task.id
    assert answer(second.task) == "say one | history"


@pytest.mark.parametrize("binding", BINDINGS)
async def test_tasks(connect, binding):
    client = await connect(binding, streaming=False)
    ids = [(await send(client, f"say {number}"))[0].task.id for number in range(3)]
    listed = await client.list_tasks(ListTasksRequest())
    assert sorted(task.id for task in listed.tasks) == sorted(ids)
    page = await client.list_tasks(ListTasksRequest(page_size=2))
    assert len(page.tasks) == 2 and page.next_page_token
    rest = await client.list_tasks(ListTasksRequest(page_size=2, page_token=page.next_page_token))
    assert sorted(task.id for task in [*page.tasks, *rest.tasks]) == sorted(ids)

    other = await connect(binding, streaming=False, name="somebody-else")
    for id in (ids[0], "unknown"):
        with pytest.raises(A2AError):
            await other.get_task(GetTaskRequest(id=id))
        with pytest.raises(A2AError):
            await other.cancel_task(CancelTaskRequest(id=id))


@pytest.mark.parametrize("binding", BINDINGS)
async def test_polling(connect, binding):
    client = await connect(binding, streaming=False, polling=True)
    [begun] = await send(client, "work")
    assert begun.task.status.state in (TaskState.TASK_STATE_SUBMITTED, TaskState.TASK_STATE_WORKING)
    with anyio.fail_after(10):
        while True:
            task = await client.get_task(GetTaskRequest(id=begun.task.id))
            if task.status.state == DONE:
                break
            await anyio.sleep(0.05)
    assert "The work is done" in answer(task)


@pytest.mark.parametrize("binding", BINDINGS)
async def test_cancel(connect, binding, open_requests):
    before = await anyio.to_thread.run_sync(open_requests)
    client = await connect(binding, streaming=False, polling=True)
    [begun] = await send(client, "forever")
    with anyio.fail_after(10):
        while await anyio.to_thread.run_sync(open_requests) != before + 1:
            await anyio.sleep(0.02)
        task = await client.cancel_task(CancelTaskRequest(id=begun.task.id))
        assert task.status.state == TaskState.TASK_STATE_CANCELED
        while await anyio.to_thread.run_sync(open_requests) != before:
            await anyio.sleep(0.02)
    # The SDK for Rust gives a canceled task again. The one for Python says that it cannot be canceled.
    again = await client.cancel_task(CancelTaskRequest(id=begun.task.id))
    assert again.status.state == TaskState.TASK_STATE_CANCELED
    done = await connect(binding, streaming=False)
    [done] = await send(done, "say Hello")
    with pytest.raises(A2AError):
        await client.cancel_task(CancelTaskRequest(id=done.task.id))


@pytest.mark.parametrize("binding", BINDINGS)
async def test_following_a_task(connect, binding):
    client = await connect(binding, streaming=False, polling=True)
    [begun] = await send(client, "work")
    with anyio.fail_after(10):
        follower = await connect(binding)
        events = [event async for event in follower.subscribe(SubscribeToTaskRequest(id=begun.task.id))]
    assert events[0].HasField("task")
    states = [event.status_update.status.state for event in events if event.HasField("status_update")]
    assert states[-1] == DONE


@pytest.mark.parametrize("binding", BINDINGS)
async def test_a_failure(connect, binding):
    for streaming in (False, True):
        client = await connect(binding, streaming=streaming)
        events = await send(client, "break")
        last = events[-1]
        status = last.status_update.status if last.HasField("status_update") else last.task.status
        assert status.state == TaskState.TASK_STATE_FAILED
        assert not any(secret in str(events) for secret in SECRETS)


@pytest.mark.parametrize("binding", BINDINGS)
async def test_a_caller_without_a_name(connect, binding):
    client = await connect(binding, streaming=False, name="nobody")
    with pytest.raises(A2AError):
        await send(client, "say Hello")
