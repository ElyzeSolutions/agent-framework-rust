"""The client of the Model Context Protocol and `hosting-mcp`."""

import anyio
import httpx2
import pytest
from mcp import Client, MCPError, StdioServerParameters
from mcp.client.streamable_http import streamable_http_client

from test_responses import SECRETS

pytestmark = pytest.mark.anyio

WAYS = [("http", "auto"), ("http", "legacy"), ("stdio", "auto"), ("stdio", "legacy")]


@pytest.fixture
def connect(url, program, person):
    """Opens a client: over HTTP or standard input and output, with the new or the old handshake."""

    def make(way: str, mode: str, name: str = person) -> Client:
        if way == "stdio":
            return Client(StdioServerParameters(command=program, args=["mcp"]), mode=mode)
        http = httpx2.AsyncClient(headers={"authorization": f"Bearer {name}"}, timeout=20)
        return Client(streamable_http_client(f"{url}/mcp", http_client=http), mode=mode)

    return make


def text(result) -> str:
    [part] = result.content
    return part.text


@pytest.mark.parametrize(("way", "mode"), WAYS)
async def test_tools(connect, way, mode):
    with anyio.fail_after(20):
        async with connect(way, mode) as client:
            assert client.server_info.name == "guides"
            tools = {tool.name: tool for tool in (await client.list_tools()).tools}
            assert sorted(tools) == ["guide", "shout"]
            assert tools["guide"].description == "Knows the way"
            assert "chat" in tools["guide"].input_schema["properties"]
            assert tools["shout"].input_schema["required"] == ["text"]

            result = await client.call_tool("guide", {"task": "weather Bern", "chat": "main"})
            assert not result.is_error
            assert text(result) == "Result: Sunny in Bern"
            result = await client.call_tool("shout", {"text": "hello"})
            assert not result.is_error
            assert text(result) == "HELLO"


@pytest.mark.parametrize(("way", "mode"), WAYS)
async def test_a_conversation(connect, way, mode):
    with anyio.fail_after(20):
        async with connect(way, mode) as client:
            await client.call_tool("guide", {"task": "say one", "chat": "a"})
            await client.call_tool("guide", {"task": "say two", "chat": "b"})
            result = await client.call_tool("guide", {"task": "history", "chat": "a"})
            assert text(result) == "say one | history"


async def test_two_people(connect):
    with anyio.fail_after(20):
        async with connect("http", "auto", "ana") as ana, connect("http", "auto", "ben") as ben:
            await ana.call_tool("guide", {"task": "say one", "chat": "same"})
            result = await ben.call_tool("guide", {"task": "history", "chat": "same"})
            assert text(result) == "history"


@pytest.mark.parametrize(("way", "mode"), WAYS)
async def test_mistakes(connect, way, mode):
    with anyio.fail_after(20):
        async with connect(way, mode) as client:
            with pytest.raises(MCPError) as error:
                await client.call_tool("unknown", {})
            assert "unknown" in str(error.value)
            for tool, arguments in [("guide", {}), ("shout", {"text": 1})]:
                try:
                    result = await client.call_tool(tool, arguments)
                except MCPError as error:
                    assert str(error)
                else:
                    assert result.is_error and text(result)
            result = await client.call_tool("guide", {"task": "fail", "chat": "main"})
            assert result.is_error
            assert not any(secret in text(result) for secret in SECRETS)
            # The connection is still good.
            assert text(await client.call_tool("shout", {"text": "ok"})) == "OK"


async def test_a_caller_without_a_name(connect):
    with anyio.fail_after(20), pytest.raises(BaseException) as error:
        async with connect("http", "auto", "nobody") as client:
            await client.list_tools()
    assert "TimeoutError" not in repr(error.value)


@pytest.mark.parametrize(("way", "mode"), WAYS)
async def test_progress(connect, way, mode):
    """The client may ask for progress. The answer must be the same."""
    seen = []

    async def note(progress, total, message):
        seen.append((progress, total, message))

    with anyio.fail_after(20):
        async with connect(way, mode) as client:
            result = await client.call_tool("guide", {"task": "work", "chat": "main"}, progress_callback=note)
            assert text(result) == "Result: The work is done"
    numbers = [progress for progress, _, _ in seen]
    assert numbers == sorted(set(numbers))


@pytest.mark.parametrize(("way", "mode"), [way for way in WAYS if way != ("http", "legacy")])
async def test_taking_a_call_back(connect, way, mode, open_requests):
    with anyio.fail_after(20):
        async with connect(way, mode) as client:
            before = await anyio.to_thread.run_sync(open_requests)
            with anyio.move_on_after(0.5) as call:
                await client.call_tool("guide", {"task": "forever", "chat": "main"})
            assert call.cancelled_caught
            while await anyio.to_thread.run_sync(open_requests) != before:
                await anyio.sleep(0.02)
            result = await client.call_tool("guide", {"task": "say still here", "chat": "main"})
            assert text(result) == "still here"


async def test_an_old_client_over_http_stops_its_call_when_it_leaves(connect, open_requests):
    """It sends a message to take the call back, and a server without sessions cannot know which call it means."""
    with anyio.fail_after(20):
        before = await anyio.to_thread.run_sync(open_requests)
        async with connect("http", "legacy") as client:
            with anyio.move_on_after(0.5):
                await client.call_tool("guide", {"task": "forever", "chat": "main"})
            result = await client.call_tool("guide", {"task": "say still here", "chat": "other"})
            assert text(result) == "still here"
        while await anyio.to_thread.run_sync(open_requests) != before:
            await anyio.sleep(0.02)


@pytest.mark.parametrize("mode", ["auto", "legacy"])
async def test_calls_at_once(connect, mode):
    results = {}

    async def call(client, number):
        results[number] = text(await client.call_tool("guide", {"task": f"say {number}", "chat": str(number)}))

    for way in ("http", "stdio"):
        with anyio.fail_after(20):
            async with connect(way, mode) as client, anyio.create_task_group() as group:
                for number in range(20):
                    group.start_soon(call, client, number)
        assert results == {number: str(number) for number in range(20)}
