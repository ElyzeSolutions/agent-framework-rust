"""The servers and the people who ask them."""

import itertools
import os
import time

import httpx2
import pytest
from openai import BaseModel, OpenAI
from pydantic import TypeAdapter

_numbers = itertools.count(1)


@pytest.fixture(scope="session")
def url() -> str:
    return os.environ["VERSUS_URL"]


@pytest.fixture(scope="session")
def program() -> str:
    return os.environ["VERSUS_PROGRAM"]


@pytest.fixture
def anyio_backend() -> str:
    return "asyncio"


@pytest.fixture
def person() -> str:
    """A new person for each test. The key of a client is the name of its person."""
    return f"person-{next(_numbers)}"


@pytest.fixture
def client_of(url):
    clients = []

    def make(name: str, path: str = "/v1", **more) -> OpenAI:
        client = OpenAI(base_url=url + path, api_key=name, max_retries=0, **{"timeout": 20, **more})
        clients.append(client)
        return client

    yield make
    for client in clients:
        client.close()


@pytest.fixture
def client(client_of, person) -> OpenAI:
    return client_of(person)


@pytest.fixture
def trusted(client_of, person) -> OpenAI:
    """A client of the server that lets all options through."""
    return client_of(person, "/open/v1")


@pytest.fixture
def open_requests(url):
    """How many requests to the model did not end."""

    def count() -> int:
        return int(httpx2.get(f"{url}/versus/open").text)

    return count


@pytest.fixture
def until():
    """Asks again until the answer is good."""

    def wait(ask, is_good, seconds: float = 10):
        end = time.monotonic() + seconds
        while True:
            answer = ask()
            if is_good(answer):
                return answer
            assert time.monotonic() < end, f"still {answer!r}"
            time.sleep(0.02)

    return wait


@pytest.fixture
def strict():
    """The client reads nearly everything without a complaint. This checks a value against its own types."""

    def check(value, kind=None):
        assert isinstance(value, BaseModel) or kind is not None
        data = value.to_dict(mode="json", exclude_unset=True) if isinstance(value, BaseModel) else value
        TypeAdapter(kind or type(value)).validate_python(data)
        return value

    return check
