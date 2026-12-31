"""The client of OpenAI and the Responses API."""

import base64
import json

import openai
import pytest
from openai.types.responses import ResponseItem, ResponseStreamEvent
from pydantic import BaseModel

SECRETS = ("10.1.2.3", "sk-secret")
PICTURE = "data:image/png;base64," + base64.b64encode(b"\x89PNG\r\n\x1a\n").decode()


def names(events) -> list[str]:
    return [event.type for event in events]


def kinds(response) -> list[str]:
    return [item.type for item in response.output]


def user(*content) -> dict:
    return {"type": "message", "role": "user", "content": list(content)}


def text(value: str) -> dict:
    return {"type": "input_text", "text": value}


def test_a_whole_answer(client, strict):
    answer = strict(client.responses.create(model="any", input="say Hello there", metadata={"topic": "test"}))
    assert answer.output_text == "Hello there"
    assert (answer.object, answer.status, answer.error) == ("response", "completed", None)
    assert kinds(answer) == ["message"]
    assert answer.usage.total_tokens == 15
    assert answer.metadata == {"topic": "test"}


@pytest.mark.parametrize("order", ["say Hello there", "weather Bern", "both", "think I am", "cut I am", "locate"])
def test_a_stream_has_the_same_answer(client, strict, order):
    events = [strict(event, ResponseStreamEvent) and event for event in map(_dict, _stream(client, order))]
    assert [event["sequence_number"] for event in events] == list(range(len(events)))
    assert events[0]["type"] == "response.created"
    assert events[1]["type"] == "response.in_progress"
    assert events[-1]["type"] in ("response.completed", "response.incomplete")
    last = events[-1]["response"]

    # Each item begins, ends and is in the answer at its place.
    added = {event["output_index"]: event["item"] for event in events if event["type"] == "response.output_item.added"}
    done = {event["output_index"]: event["item"] for event in events if event["type"] == "response.output_item.done"}
    assert sorted(added) == sorted(done) == list(range(len(last["output"])))
    for place, item in enumerate(last["output"]):
        assert added[place]["id"] == done[place]["id"] == item["id"]
        assert done[place] == item

    whole = client.responses.create(model="any", input=order)
    assert [item["type"] for item in last["output"]] == kinds(whole)


def _stream(client, order):
    with client.responses.create(model="any", input=order, stream=True) as events:
        yield from events


def _dict(event) -> dict:
    return event.to_dict(mode="json")


@pytest.mark.parametrize("order", ["say Hello there", "weather Bern", "both", "think I am", "locate"])
def test_the_stream_helper_builds_the_answer(client, order):
    with client.responses.stream(model="any", input=order) as stream:
        seen = names(stream)
        answer = stream.get_final_response()
    assert seen[-1] == "response.completed"
    whole = client.responses.create(model="any", input=order)
    assert kinds(answer) == kinds(whole)
    assert answer.output_text == whole.output_text


def test_reasoning(client):
    answer = client.responses.create(model="any", input="think I am")
    assert kinds(answer) == ["reasoning", "message"]
    assert answer.output_text == "I am"


def test_an_answer_that_is_cut(client, strict):
    answer = strict(client.responses.create(model="any", input="cut I am"))
    assert answer.status == "incomplete"
    assert answer.incomplete_details.reason == "max_output_tokens"


def test_an_answer_can_be_read_again_and_deleted(client, client_of, strict):
    first = client.responses.create(model="any", input="say Hello")
    again = strict(client.responses.retrieve(first.id))
    assert again.to_dict() == first.to_dict()
    with pytest.raises(openai.NotFoundError):
        client_of("somebody-else").responses.retrieve(first.id)
    with pytest.raises(openai.NotFoundError):
        client_of("somebody-else").responses.delete(first.id)
    client.responses.delete(first.id)
    with pytest.raises(openai.NotFoundError):
        client.responses.retrieve(first.id)


def test_an_answer_that_is_not_stored(client):
    answer = client.responses.create(model="any", input="say Hello", store=False)
    assert answer.output_text == "Hello"
    with pytest.raises(openai.NotFoundError):
        client.responses.retrieve(answer.id)


def test_going_on_after_an_answer(client, client_of):
    first = client.responses.create(model="any", input="say one")
    second = client.responses.create(model="any", input="say two", previous_response_id=first.id)
    assert second.previous_response_id == first.id
    # Two different answers can come after one.
    third = client.responses.create(model="any", input="history", previous_response_id=second.id)
    other = client.responses.create(model="any", input="history", previous_response_id=first.id)
    assert third.output_text == "say one | say two | history"
    assert other.output_text == "say one | history"

    for asker, id in [(client, "resp_unknown"), (client_of("somebody-else"), first.id)]:
        with pytest.raises(openai.BadRequestError) as error:
            asker.responses.create(model="any", input="history", previous_response_id=id)
        assert error.value.code == "previous_response_not_found"
        assert error.value.param == "previous_response_id"


def test_sending_the_whole_answer_back(client):
    """A client without a stored answer adds the output to its next input."""
    order = [user(text("weather Bern"))]
    first = client.responses.create(model="any", input=order, store=False)
    order += [item.to_dict() for item in first.output]
    order.append(user(text("history")))
    second = client.responses.create(model="any", input=order, store=False)
    assert second.output_text == "weather Bern | history"


def test_the_input_of_an_answer(client, strict):
    order = [user(text(f"say {number}")) for number in range(5)]
    answer = client.responses.create(model="any", input=order)

    def read(**settings) -> list[str]:
        items = client.responses.input_items.list(answer.id, **settings)
        return [strict(item.to_dict(), ResponseItem)["content"][0]["text"] for item in items]

    assert read(order="asc") == [f"say {number}" for number in range(5)]
    assert read() == read(order="desc") == [f"say {number}" for number in reversed(range(5))]
    # The client asks for the next pages by itself.
    assert read(order="asc", limit=2) == read(order="asc")
    page = client.responses.input_items.list(answer.id, order="asc", limit=2)
    assert page.has_more and len(page.data) == 2


def test_a_tool_of_the_server(client, strict):
    answer = strict(client.responses.create(model="any", input="weather Bern"))
    assert answer.output_text == "Result: Sunny in Bern"
    calls = [item for item in answer.output if item.type == "function_call"]
    assert [json.loads(call.arguments) for call in calls] == [{"city": "Bern"}]


def test_a_tool_of_the_caller(client, strict):
    asked = strict(client.responses.create(model="any", input="locate"))
    [call] = [item for item in asked.output if item.type == "function_call"]
    assert call.name == "locate"
    result = {"type": "function_call_output", "call_id": call.call_id, "output": "Bern"}
    answer = client.responses.create(model="any", input=[result], previous_response_id=asked.id)
    assert answer.output_text == "Result: Bern"


def test_a_tool_that_the_caller_brings(trusted):
    tool = {
        "type": "function",
        "name": "their_tool",
        "description": "",
        "parameters": {"type": "object", "properties": {"text": {"type": "string"}}},
        "strict": False,
    }
    asked = trusted.responses.create(model="any", input="theirs Hi", tools=[tool])
    [call] = [item for item in asked.output if item.type == "function_call"]
    assert (call.name, json.loads(call.arguments)) == ("their_tool", {"text": "Hi"})
    result = {"type": "function_call_output", "call_id": call.call_id, "output": "done"}
    answer = trusted.responses.create(
        model="any", input=[result], tools=[tool], previous_response_id=asked.id
    )
    assert answer.output_text == "Result: done"


@pytest.mark.parametrize("approve", [True, False])
def test_a_tool_that_needs_a_person(client, strict, approve):
    asked = strict(client.responses.create(model="any", input="delete old.txt"))
    [question] = [item for item in asked.output if item.type == "mcp_approval_request"]
    assert (question.name, json.loads(question.arguments)) == ("delete_file", {"path": "old.txt"})
    decision = {
        "type": "mcp_approval_response",
        "approval_request_id": question.id,
        "approve": approve,
    }
    answer = client.responses.create(model="any", input=[decision], previous_response_id=asked.id)
    assert ("Deleted old.txt" in answer.output_text) == approve
    with pytest.raises(openai.BadRequestError):
        client.responses.create(model="any", input=[decision], previous_response_id=asked.id)


def test_pictures_and_files(client):
    parts = [
        text("look"),
        {"type": "input_image", "image_url": PICTURE, "detail": "low"},
        {"type": "input_image", "image_url": "https://example.com/a.png", "detail": "auto"},
        {"type": "input_file", "file_data": PICTURE.replace("image/png", "application/pdf"), "filename": "a.pdf"},
        {"type": "input_file", "file_id": "file_1"},
    ]
    answer = client.responses.create(model="any", input=[user(*parts)])
    seen = answer.output_text.split(", ")
    assert seen[0].startswith("text")
    assert [part.split()[0] for part in seen[1:]] == ["data", "uri", "data", "hosted_file"]
    assert "image/png" in seen[1] and "application/pdf" in seen[3]


def test_options(client, trusted):
    settings = {"model": "any", "input": "options", "temperature": 0.5, "max_output_tokens": 50}
    assert client.responses.create(**settings).output_text == "Some(0.5) Some(50)"
    assert trusted.responses.create(**settings).output_text == "Some(0.5) Some(50)"


class City(BaseModel):
    city: str


def test_a_typed_answer(trusted):
    answer = trusted.responses.parse(model="any", input='say {"city": "Bern"}', text_format=City)
    assert answer.output_parsed == City(city="Bern")
    with trusted.responses.stream(model="any", input='say {"city": "Bern"}', text_format=City) as stream:
        assert stream.get_final_response().output_parsed == City(city="Bern")


def test_errors(client, client_of):
    with pytest.raises(openai.AuthenticationError) as error:
        client_of("nobody").responses.create(model="any", input="say Hello")
    assert error.value.code == "unauthorized"
    for wrong in ("", [], [{"type": "surprise"}]):
        with pytest.raises(openai.BadRequestError) as error:
            client.responses.create(model="any", input=wrong)
        assert error.value.type == "invalid_request_error"
        assert error.value.message
    with pytest.raises(openai.InternalServerError) as error:
        client.responses.create(model="any", input="fail")
    assert error.value.code == "server_error"
    assert not any(secret in str(error.value) for secret in SECRETS)
    with pytest.raises(openai.APIStatusError) as error:
        client.responses.create(model="any", input="x" * (21 * 1024 * 1024))
    assert error.value.status_code == 413


@pytest.mark.parametrize("order", ["fail", "break"])
def test_a_stream_that_fails(client, strict, order):
    events = list(_stream(client, order))
    for event in events:
        strict(_dict(event), ResponseStreamEvent)
    last = events[-1]
    assert last.type == "response.failed"
    assert (last.response.status, last.response.error.code) == ("failed", "server_error")
    assert not any(secret in str(events) for secret in SECRETS)
    # An answer that failed can be read again too.
    assert client.responses.retrieve(last.response.id).status == "failed"


def test_in_the_background(client, strict, until):
    begun = strict(client.responses.create(model="any", input="work", background=True))
    assert begun.status in ("queued", "in_progress")
    assert begun.background is True
    end = until(
        lambda: strict(client.responses.retrieve(begun.id)),
        lambda answer: answer.status not in ("queued", "in_progress"),
    )
    assert (end.status, end.output_text) == ("completed", "Result: The work is done")


def test_a_background_stream_goes_on_after_a_break(client, client_of):
    """The connection breaks in the middle. The client comes back with the number of its last event."""
    first = []
    with client.responses.create(model="any", input="work", background=True, stream=True) as events:
        for event in events:
            first.append(event)
            if event.type == "response.output_item.added":
                break
    id = first[0].response.id
    rest = list(client.responses.retrieve(id, stream=True, starting_after=first[-1].sequence_number))
    numbers = [event.sequence_number for event in first + rest]
    assert numbers == list(range(len(numbers)))
    assert rest[-1].type == "response.completed"
    assert rest[-1].response.output_text == "Result: The work is done"
    everything = list(client.responses.retrieve(id, stream=True))
    assert [event.to_dict() for event in everything] == [event.to_dict() for event in first + rest]
    with pytest.raises(openai.NotFoundError):
        list(client_of("somebody-else").responses.retrieve(id, stream=True))


def test_cancel(client, client_of, strict, until, open_requests):
    before = open_requests()
    begun = client.responses.create(model="any", input="forever", background=True)
    until(open_requests, lambda count: count == before + 1)
    with pytest.raises(openai.NotFoundError):
        client_of("somebody-else").responses.cancel(begun.id)
    ended = strict(client.responses.cancel(begun.id))
    assert ended.status == "cancelled"
    assert client.responses.retrieve(begun.id).status == "cancelled"
    until(open_requests, lambda count: count == before)

    done = client.responses.create(model="any", input="say Hello")
    with pytest.raises(openai.BadRequestError):
        client.responses.cancel(done.id)


def test_deleting_an_answer_that_runs(client, until, open_requests):
    before = open_requests()
    begun = client.responses.create(model="any", input="forever", background=True)
    until(open_requests, lambda count: count == before + 1)
    client.responses.delete(begun.id)
    until(open_requests, lambda count: count == before)


def test_a_caller_who_goes_away(client, client_of, person, until, open_requests):
    before = open_requests()
    with client.responses.create(model="any", input="forever", stream=True) as events:
        for event in events:
            if event.type == "response.output_text.delta":
                break
        assert open_requests() == before + 1
    until(open_requests, lambda count: count == before)

    with pytest.raises(openai.APITimeoutError):
        client_of(person, timeout=0.5).responses.create(model="any", input="forever")
    until(open_requests, lambda count: count == before)


def test_the_steps_of_a_workflow(client_of, person):
    """The client has no type for the item. It must read the answer anyway."""
    client = client_of(person, "/steps/v1")
    answer = client.responses.create(model="any", input="go")
    assert kinds(answer) == ["executor_action", "executor_action", "message"]
    assert answer.output_text == "I found a fact"
    with client.responses.stream(model="any", input="go") as stream:
        seen = names(stream)
        final = stream.get_final_response()
    assert seen[-1] == "response.completed"
    assert final.output_text == "I found a fact"
