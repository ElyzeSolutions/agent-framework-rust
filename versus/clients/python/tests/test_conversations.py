"""The client of OpenAI and the Conversations API."""

import openai
import pytest
from openai.types.conversations import ConversationItem


def message(text: str) -> dict:
    return {"type": "message", "role": "user", "content": text}


def texts(items) -> list[str]:
    return [item.content[0].text for item in items if item.type == "message"]


def test_a_conversation(client, client_of, strict):
    made = strict(client.conversations.create(metadata={"topic": "a"}, items=[message("one")]))
    assert made.object == "conversation"
    assert strict(client.conversations.retrieve(made.id)).metadata == {"topic": "a"}
    changed = strict(client.conversations.update(made.id, metadata={"topic": "b"}))
    assert changed.metadata == {"topic": "b"}
    assert changed.created_at == made.created_at

    other = client_of("somebody-else")
    for ask in (
        lambda: other.conversations.retrieve(made.id),
        lambda: other.conversations.update(made.id, metadata={}),
        lambda: other.conversations.delete(made.id),
        lambda: list(other.conversations.items.list(made.id)),
        lambda: other.conversations.items.create(made.id, items=[message("mine")]),
        lambda: other.responses.create(model="any", input="history", conversation=made.id),
    ):
        with pytest.raises(openai.NotFoundError):
            ask()

    gone = strict(client.conversations.delete(made.id))
    assert (gone.id, gone.deleted, gone.object) == (made.id, True, "conversation.deleted")
    with pytest.raises(openai.NotFoundError):
        client.conversations.retrieve(made.id)


def test_items(client, strict):
    id = client.conversations.create().id
    added = strict(client.conversations.items.create(id, items=[message(f"text {number}") for number in range(5)]))
    assert len(added.data) == 5
    assert (added.first_id, added.last_id) == (added.data[0].id, added.data[-1].id)

    def read(**settings):
        items = list(client.conversations.items.list(id, **settings))
        for item in items:
            strict(item.to_dict(), ConversationItem)
        return texts(items)

    assert read(order="asc") == [f"text {number}" for number in range(5)]
    assert read() == list(reversed(read(order="asc")))
    assert read(order="asc", limit=2) == read(order="asc")
    assert read(order="asc", after=added.data[2].id) == ["text 3", "text 4"]

    one = client.conversations.items.retrieve(added.data[1].id, conversation_id=id)
    assert texts([one]) == ["text 1"]
    left = strict(client.conversations.items.delete(one.id, conversation_id=id))
    assert left.id == id
    assert read(order="asc") == ["text 0", "text 2", "text 3", "text 4"]
    with pytest.raises(openai.NotFoundError):
        client.conversations.items.retrieve(one.id, conversation_id=id)


def test_answers_in_a_conversation(client, strict):
    id = client.conversations.create(items=[message("before")]).id
    first = strict(client.responses.create(model="any", input="say one", conversation=id))
    assert first.conversation.id == id
    client.conversations.items.create(id, items=[message("between")])
    with client.responses.stream(model="any", input="history", conversation={"id": id}) as stream:
        stream.until_done()
        second = stream.get_final_response()
    assert second.output_text == "before | say one | between | history"
    items = client.conversations.items.list(id, order="asc")
    assert texts(items) == ["before", "say one", "one", "between", "history", second.output_text]


def test_a_tool_in_a_conversation(client, strict):
    id = client.conversations.create().id
    client.responses.create(model="any", input="weather Bern", conversation=id)
    items = list(client.conversations.items.list(id, order="asc"))
    for item in items:
        strict(item.to_dict(), ConversationItem)
    assert "function_call" in [item.type for item in items]
    again = client.responses.create(model="any", input="history", conversation=id)
    assert again.output_text == "weather Bern | history"


def test_a_conversation_that_is_not_there(client):
    with pytest.raises(openai.NotFoundError):
        client.responses.create(model="any", input="say Hello", conversation="conv_unknown")
