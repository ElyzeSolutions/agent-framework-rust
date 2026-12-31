//! Python code for the tests of the check. It comes from the tests of .NET.

/// Names of the loader of a module.
pub const LOADER_ACCESS: [&str; 9] = [
    "__loader__",
    "__spec__",
    "loader = __loader__",
    "loaders = [__loader__]\nprint(loaders[0])",
    "def get_loader(loader=__loader__):\n    return loader",
    "__loader__.load_module('builtins').eval('40 + 2')",
    "__loader__.load_module('builtins').exec('answer = 42')",
    "__loader__.load_module('builtins').open('example.txt', 'w')",
    "__spec__.loader.load_module('builtins').eval('40 + 2')",
];

/// Texts that read attributes when they are formatted.
pub const STRING_FORMAT: [&str; 7] = [
    "\"{0.__class__.__bases__}\".format(())",
    "def inner():\n    return 1\n\"{0.__globals__!r}\".format(inner)",
    "def inner():\n    return 1\n\"{0.__globals__[__builtins__]}\".format(inner)",
    "\"{value.__class__}\".format_map({'value': ()})",
    "formatter = \"{0.__class__}\".format\nformatter(())",
    "str.format(\"{0.__class__}\", ())",
    "\"{0:{1.__class__}}\".format('value', ())",
];

/// Helpers that evaluate annotations, with the name that the check says.
pub const RUNTIME_EVALUATION: [(&str, &str); 18] = [
    (
        "import typing\nreference = typing.ForwardRef('int')\nreference._evaluate({}, {}, set())",
        "_evaluate",
    ),
    (
        "from typing import ForwardRef\nresolve = ForwardRef('int')._evaluate",
        "_evaluate",
    ),
    (
        "import typing as t\nresolvers = [t.ForwardRef('int').evaluate]",
        "evaluate",
    ),
    (
        "from collections import namedtuple\nvalue = namedtuple('Value', ['evaluate'])(1)\nvalue.evaluate",
        "evaluate",
    ),
    (
        "import typing\ntyping.get_type_hints(lambda: 1)",
        "get_type_hints",
    ),
    (
        "from typing import get_type_hints as resolve\nresolve(lambda: 1)",
        "get_type_hints",
    ),
    (
        "import typing\nresolvers = {'resolve': typing.get_type_hints}\nresolvers['resolve'](lambda: 1)",
        "get_type_hints",
    ),
    (
        "import typing\ntyping._eval_type(int, {}, {})",
        "_eval_type",
    ),
    (
        "from typing import _eval_type as resolve\nresolve(int, {}, {})",
        "_eval_type",
    ),
    (
        "import typing\ntyping.evaluate_forward_ref(typing.ForwardRef('int'))",
        "evaluate_forward_ref",
    ),
    (
        "from typing import evaluate_forward_ref as resolve",
        "evaluate_forward_ref",
    ),
    (
        "import typing\ntyping.get_annotations(lambda: 1, eval_str=False)",
        "get_annotations",
    ),
    (
        "from typing import get_annotations as annotations",
        "get_annotations",
    ),
    (
        "import functools\n@functools.singledispatch\ndef dispatch(value):\n    return value\n@dispatch.register\ndef handle(value: 'int'):\n    return value",
        "singledispatch",
    ),
    (
        "from functools import singledispatch as dispatch\n@dispatch\ndef identity(value):\n    return value\n@identity.register(int)\ndef handle(value):\n    return value",
        "singledispatch",
    ),
    (
        "import functools as f\nfactories = [f.singledispatch]",
        "singledispatch",
    ),
    (
        "import functools\nmethod = functools.singledispatchmethod(lambda value: value)",
        "singledispatchmethod",
    ),
    (
        "from functools import singledispatchmethod as method",
        "singledispatchmethod",
    ),
];

/// Frames of running code, with the name that the check says.
pub const FRAME_ACCESS: [(&str, &str); 10] = [
    (
        "generator = (value for value in [1])\ngenerator.gi_frame",
        "gi_frame",
    ),
    (
        "generator = (value for value in [1])\nframe = generator.gi_frame",
        "gi_frame",
    ),
    (
        "generators = [(value for value in [1])]\nframes = [generators[0].gi_frame]",
        "gi_frame",
    ),
    (
        "async def value():\n    return 1\ncoroutine = value()\ncoroutine.cr_frame",
        "cr_frame",
    ),
    (
        "async def value():\n    return 1\ncoroutines = [value()]\nframe = coroutines[0].cr_frame",
        "cr_frame",
    ),
    (
        "iterator = []\ngenerator = (value async for value in iterator)\ngenerator.ag_frame",
        "ag_frame",
    ),
    (
        "iterator = []\ngenerators = [(value async for value in iterator)]\nframe = generators[0].ag_frame",
        "ag_frame",
    ),
    (
        "import asyncio\nframe = asyncio.current_task().get_stack()[-1]\nframe.f_builtins",
        "f_builtins",
    ),
    (
        "import asyncio\nframes = asyncio.current_task().get_stack()\nglobals_map = frames[-1].f_globals",
        "f_globals",
    ),
    (
        "import asyncio\npayloads = [asyncio.current_task().get_stack()[-1].f_locals]",
        "f_locals",
    ),
];

/// Private ways to start a program, with the name that the check says.
pub const PROCESS_CAPABILITIES: [(&str, &str); 13] = [
    (
        "import asyncio\nfactory = asyncio.get_running_loop()._make_subprocess_transport",
        "_make_subprocess_transport",
    ),
    (
        "import asyncio as a\nfactories = [a.get_event_loop()._make_subprocess_transport]",
        "_make_subprocess_transport",
    ),
    (
        "def use(loop):\n    return loop._make_subprocess_transport",
        "_make_subprocess_transport",
    ),
    (
        "import asyncio.unix_events as events\nfactory = events._UnixSubprocessTransport",
        "_UnixSubprocessTransport",
    ),
    (
        "from asyncio import unix_events\nfactory = unix_events._UnixSubprocessTransport",
        "_UnixSubprocessTransport",
    ),
    (
        "from asyncio.unix_events import _UnixSubprocessTransport as factory",
        "_UnixSubprocessTransport",
    ),
    (
        "import asyncio.windows_events as events\nfactory = events._WindowsSubprocessTransport",
        "_WindowsSubprocessTransport",
    ),
    (
        "from asyncio import windows_events\nfactory = windows_events._WindowsSubprocessTransport",
        "_WindowsSubprocessTransport",
    ),
    (
        "from asyncio.windows_events import _WindowsSubprocessTransport as factory",
        "_WindowsSubprocessTransport",
    ),
    (
        "import asyncio.windows_utils as helpers\nfactory = helpers.Popen",
        "Popen",
    ),
    (
        "from asyncio.windows_utils import Popen as factory",
        "Popen",
    ),
    (
        "import asyncio.windows_events as events\napi = events._winapi",
        "_winapi",
    ),
    (
        "from asyncio.windows_events import _winapi as api",
        "_winapi",
    ),
];

/// What stays forbidden with lists of the program. `true` stands for empty lists.
pub const WITH_OWN_LISTS: [(&str, &str, bool); 33] = [
    (
        "import typing\nresolve = typing.get_type_hints",
        "get_type_hints",
        true,
    ),
    (
        "import typing\nresolve = typing.get_type_hints",
        "get_type_hints",
        false,
    ),
    (
        "import functools\nfactory = functools.singledispatch",
        "singledispatch",
        true,
    ),
    (
        "import functools\nfactory = functools.singledispatch",
        "singledispatch",
        false,
    ),
    (
        "frame = (value for value in [1]).gi_frame",
        "gi_frame",
        true,
    ),
    (
        "frame = (value for value in [1]).gi_frame",
        "gi_frame",
        false,
    ),
    (
        "async def value():\n    return 1\nframe = value().cr_frame",
        "cr_frame",
        true,
    ),
    (
        "async def value():\n    return 1\nframe = value().cr_frame",
        "cr_frame",
        false,
    ),
    (
        "iterator = []\nframe = (value async for value in iterator).ag_frame",
        "ag_frame",
        true,
    ),
    (
        "iterator = []\nframe = (value async for value in iterator).ag_frame",
        "ag_frame",
        false,
    ),
    (
        "import asyncio\nframe = asyncio.current_task().get_stack()[-1].f_builtins",
        "f_builtins",
        true,
    ),
    (
        "import asyncio\nframe = asyncio.current_task().get_stack()[-1].f_builtins",
        "f_builtins",
        false,
    ),
    (
        "import asyncio\nframe = asyncio.current_task().get_stack()[-1].f_globals",
        "f_globals",
        true,
    ),
    (
        "import asyncio\nframe = asyncio.current_task().get_stack()[-1].f_globals",
        "f_globals",
        false,
    ),
    (
        "import asyncio\nframe = asyncio.current_task().get_stack()[-1].f_locals",
        "f_locals",
        true,
    ),
    (
        "import asyncio\nframe = asyncio.current_task().get_stack()[-1].f_locals",
        "f_locals",
        false,
    ),
    (
        "from typing import get_type_hints as resolve",
        "get_type_hints",
        false,
    ),
    (
        "from functools import singledispatch as dispatch",
        "singledispatch",
        false,
    ),
    (
        "import asyncio\nfactory = asyncio.get_event_loop()._make_subprocess_transport",
        "_make_subprocess_transport",
        true,
    ),
    (
        "import asyncio\nfactory = asyncio.get_event_loop()._make_subprocess_transport",
        "_make_subprocess_transport",
        false,
    ),
    (
        "import asyncio.unix_events as events\nfactory = events._UnixSubprocessTransport",
        "_UnixSubprocessTransport",
        true,
    ),
    (
        "import asyncio.unix_events as events\nfactory = events._UnixSubprocessTransport",
        "_UnixSubprocessTransport",
        false,
    ),
    (
        "import asyncio.windows_events as events\nfactory = events._WindowsSubprocessTransport",
        "_WindowsSubprocessTransport",
        true,
    ),
    (
        "import asyncio.windows_events as events\nfactory = events._WindowsSubprocessTransport",
        "_WindowsSubprocessTransport",
        false,
    ),
    (
        "import asyncio.windows_utils as helpers\nfactory = helpers.Popen",
        "Popen",
        true,
    ),
    (
        "import asyncio.windows_utils as helpers\nfactory = helpers.Popen",
        "Popen",
        false,
    ),
    (
        "import asyncio.windows_events as events\napi = events._winapi",
        "_winapi",
        true,
    ),
    (
        "import asyncio.windows_events as events\napi = events._winapi",
        "_winapi",
        false,
    ),
    (
        "from injected import _make_subprocess_transport as factory",
        "_make_subprocess_transport",
        false,
    ),
    (
        "from injected import _UnixSubprocessTransport as factory",
        "_UnixSubprocessTransport",
        false,
    ),
    (
        "from injected import _WindowsSubprocessTransport as factory",
        "_WindowsSubprocessTransport",
        false,
    ),
    ("from injected import Popen as factory", "Popen", false),
    ("from injected import _winapi as api", "_winapi", false),
];

/// Allowed code with a part of its result.
pub const ALLOWED_HELPERS: [(&str, &str); 7] = [
    (
        "from typing import ForwardRef, List, Optional, TypeVar, Union\nT = TypeVar('T')\nAlias = Union[int, str]\nvalues: List[int] = [1, 2, 3]\noptional: Optional[str] = None\nreference = ForwardRef('int')\ndef identity(value: 'T') -> 'T':\n    return value\nprint(reference)\nsum(identity(values))",
        "6",
    ),
    (
        "from functools import lru_cache, partial\n@lru_cache(maxsize=8)\ndef add(a, b):\n    return a + b\nincrement = partial(add, 1)\nincrement(2)",
        "3",
    ),
    (
        "async def add(a, b):\n    return a + b\nsum(value * 2 for value in [1, 2, 3]) + await add(1, 1)",
        "14",
    ),
    (
        "import asyncio\nprint(len(asyncio.current_task().get_stack()) > 0)",
        "True",
    ),
    (
        "import asyncio\nprint(asyncio.get_running_loop().is_running())",
        "True",
    ),
    (
        "from collections.abc import MutableMapping\nprint(MutableMapping.register(dict) is dict)",
        "True",
    ),
    ("def evaluate(value):\n    return value\nevaluate(5)", "5"),
];

/// The list, whether it is empty, the code, and whether the code is allowed.
pub const LISTS: [(&str, bool, &str, bool); 12] = [
    ("AllowedImports", true, "import math", false),
    ("AllowedImports", false, "import math", false),
    (
        "AllowedImports",
        false,
        "import collections\nprint('ok')",
        true,
    ),
    ("BlockedImports", true, "import sys\nprint('ok')", true),
    ("BlockedImports", false, "import math", false),
    ("BlockedImports", false, "import sys\nprint('ok')", true),
    ("AllowedBuiltins", true, "print('ok')", false),
    ("AllowedBuiltins", false, "print('ok')", false),
    ("AllowedBuiltins", false, "str(1)", true),
    ("BlockedBuiltins", true, "__loader__ is not None", true),
    ("BlockedBuiltins", false, "print('ok')", false),
    ("BlockedBuiltins", false, "__loader__ is not None", true),
];
