"""A made-up file for the tests of this tool.

def test_in_docstring():
"""

import pytest

TEXT = '''
def test_in_string(): "'
'''  # def test_in_comment():


@pytest.mark.parametrize(
    "value",
    ["def test_a(", 'it\'s', r"\"("],
)
def test_first(value):
    def test_helper():
        return value

    assert test_helper()


class TestHTTPLoop:
    """It has "quotes" and (brackets."""

    x = (
        1,
    )

    async def test_runs(
        self,
    ) -> None:
        pass

    class TestInner:
        def test_deep(self): pass

    def helper(self): pass


class _Tool:
    def test_not_collected(self): pass


if TEXT:
    def test_in_condition(): pass
