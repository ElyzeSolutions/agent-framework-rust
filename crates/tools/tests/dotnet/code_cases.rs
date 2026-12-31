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

/// Ways to the functions of `os` that start programs or change something.
pub const OS_ACCESS: [&str; 53] = [
    "import os\nos.system('id')",
    "import os as x\nx.system('id')",
    "import os\n_o = os\n_o.system('id')",
    "import os as x\na = x\nb = a\nb.popen('id')",
    "import os.path\nos.system('id')",
    "import os\nos.path.os.system('id')",
    "import os\nos.path.os.popen('id')",
    "import os.path as p\np.os.system('id')",
    "from os import path as p\np.os.popen('id')",
    "import pathlib\npathlib.os.system('id')",
    "import random\nrandom._os.system('id')",
    "from pathlib import os as o\no.system('id')",
    "from random import _os as o\no.system('id')",
    "import os\nq = os.path\nq.os.system('id')",
    "import os\nq = os.path.os\nq.system('id')",
    "import os\nq: object = os.path\nq.os.system('id')",
    "import os\nq, _ = (os.path, 1)\nq.os.system('id')",
    "import os\n[q, _] = [os.path, 1]\nq.os.system('id')",
    "import os\nq = [os.path][0]\nq.os.system('id')",
    "import os\nq = (os.path,)[0]\nq.os.system('id')",
    "import os\nq = {'path': os.path}['path']\nq.os.system('id')",
    "import os\nq = ([os] + [])[0]\nq.system('id')",
    "import os\nq = [value for value in [os]][0]\nq.system('id')",
    "import os\n_, *values = (1, 2, os)\nvalues[1].system('id')",
    "import os\nvalues = []\nvalues += [os]\nvalues[0].system('id')",
    "import os\nos.path.__dict__['os'].system('id')",
    "import os\nos.path.os.__dict__['system']('id')",
    "import os\ngetattr(os.path, 'os').system('id')",
    "import os\nos.environ['KEY'] = 'value'",
    "import os\nos.environ.update({'KEY': 'value'})",
    "import os\nprint(os.path.exists('file'))",
    "import os\ndef get_path():\n    return os.path\nget_path().os.system('id')",
    "import os\ndef identity(value):\n    return value\nidentity(os.path).os.system('id')",
    "import typing\ntyping.sys.modules['os'].system('id')",
    "import asyncio\nawait asyncio.create_subprocess_exec('id')",
    "import asyncio\nawait asyncio.open_connection('localhost', 80)",
    "from typing import sys as s\ns.modules['os'].system('id')",
    "from typing import __dict__ as namespace\nnamespace['__builtins__']['__import__']('os').system('id')",
    "__builtins__['__import__']('os').system('id')",
    "load = __import__\nload('os').system('id')",
    "namespace = globals\nnamespace()['__builtins__']['__import__']('os').system('id')",
    "from asyncio import create_subprocess_exec as start\nawait start('id')",
    "from asyncio import open_connection as connect\nawait connect('localhost', 80)",
    "import os\nmatch (os.environ,):\n    case (env,):\n        env['KEY'] = 'value'",
    "import os\ndef print(value):\n    return value\nq = print(os)\nq.system('id')",
    "import os\ndef list(value):\n    return value\nenv = list(os.environ)\nenv['KEY'] = 'value'",
    "import os\ndef use(print):\n    q = print(os)\n    q.system('id')\nuse(lambda value: value)",
    "import os\nos.environ.keys()._mapping['KEY'] = 'value'",
    "import os\nos.environ.items()._mapping['KEY'] = 'value'",
    "import os\nos.environ.values()._mapping['KEY'] = 'value'",
    "import os\na, _ = (os, 1)\na.system('id')",
    "import os\n[a, _] = [os, 1]\na.system('id')",
    "import os\nx: object = os\nx.system('id')",
];

/// The same, when the name gets its value after the function that uses it.
pub const LATE_OS_ACCESS: [&str; 29] = [
    "import os\ndef use():\n    cap.popen()\ncap = os\nuse()",
    "import os\nasync def use():\n    cap.popen()\ncap = os\nawait use()",
    "import os\nuse = lambda: cap.popen()\ncap = os\nuse()",
    "import os\ndef outer():\n    def use():\n        cap.popen()\n    cap = os\n    use()\nouter()",
    "def use():\n    cap.popen()\nimport os as cap\nuse()",
    "import os\ndef use():\n    cap.popen()\ncap: object = os\nuse()",
    "import os\ndef use():\n    cap.popen()\ncap = other = os\nuse()",
    "import os\ndef use():\n    cap.popen()\ncap, _ = (os, 0)\nuse()",
    "import os\ndef use():\n    cap.popen()\n[cap, _] = [os, 0]\nuse()",
    "import os\ndef use():\n    caps[0].popen()\n_, *caps = (0, os)\nuse()",
    "import os\nfor iteration in range(2):\n    if iteration:\n        cap.popen()\n    cap = os",
    "import os\niteration = 0\nwhile iteration < 2:\n    if iteration:\n        cap.popen()\n    cap = os\n    iteration += 1",
    "import os\ndef use():\n    for cap in values:\n        cap.popen()\nvalues = [os]\nuse()",
    "import os\nasync def use():\n    async for cap in values:\n        cap.popen()\nvalues = [os]",
    "import os\ndef use():\n    caps[0].popen()\ncaps = [os]\nuse()",
    "import os\ndef use():\n    caps['module'].popen()\ncaps = {'module': os}\nuse()",
    "import os\ndef use():\n    caps[0]['module'].popen()\nvalues = [{'module': os}]\ncaps = values\nuse()",
    "import os\ndef use():\n    return cap\ncap = os\nuse()",
    "import os\nuse = lambda: cap\ncap = os\nuse()",
    "import os\ndef use():\n    def inner(value=cap):\n        return 1\n    return inner()\ncap = os\nuse()",
    "import os\ndef identity(value):\n    return value\ndef use():\n    identity(cap)\ncap = os\nuse()",
    "import os\ndef use(target):\n    target.value = cap\ncap = os",
    "import os\ndef use(target):\n    target[0] = cap\ncap = os",
    "import os\ndef use():\n    env['KEY'] = 'value'\nenv = os.environ\nuse()",
    "import os\ndef use():\n    caps = []\n    caps += [cap]\ncap = os\nuse()",
    "import os\ndef use():\n    return [value for value in caps]\ncaps = [os]\nuse()",
    "import os\ndef use():\n    match cap:\n        case value:\n            print(value)\ncap = os\nuse()",
    "import os\ndef use():\n    print(cap.path.exists('file'))\ncap = os\nuse()",
    "def use(cap):\n    cap.popen()\ndef other():\n    import os as cap",
];

/// Names that go in a circle, and whether the code is allowed.
pub const CYCLES: [(&str, bool); 6] = [
    ("first = second\nsecond = first", true),
    ("first = [second]\nsecond = [first]", true),
    (
        "import os\nfirst = os\nsecond = first\nfirst = second\nfirst.popen()",
        false,
    ),
    (
        "import os\nvalues = [os]\nvalues = [values]\nvalues[0][0].popen()",
        false,
    ),
    ("import os\ncap = os\ncap = cap.path", false),
    (
        "import os\nfirst = os\nsecond = first.path\nfirst = second.path",
        false,
    ),
];

/// What the code can do with `os`.
pub const ALLOWED_OS_ACCESS: [&str; 17] = [
    "import os\nprint(os.environ.get('PATH') is not None)",
    "import os\nprint(os.environ['PATH'] if 'PATH' in os.environ else '')",
    "import os\nenv = os.environ\nprint(list(env))",
    "import os as x\nprint(x.path.join('a', 'b'))",
    "import os.path as p\nprint(p.join('a', 'b'))",
    "from os import path as p\nprint(p.basename('a/b'))",
    "import os\np = os.path\nprint(p.normpath('a/../b'))",
    "import os\np, env = (os.path, os.environ)\nprint(p.join('a', 'b'))\nprint(env.get('PATH'))",
    "import os\njoin = os.path.join\nprint(join('a', 'b'))",
    "import os\ndef use():\n    print(path.join('a', 'b'))\npath = os.path\nuse()",
    "import os\nasync def use():\n    print(path.basename('a/b'))\npath = os.path\nawait use()",
    "def use():\n    print(path.join('a', 'b'))\nfrom os import path\nuse()",
    "def use():\n    print(path.join('a', 'b'))\nimport os.path as path\nuse()",
    "import os\nuse = lambda: join('a', 'b')\njoin = os.path.join\nprint(use())",
    "import os\ndef use():\n    print(path.join('a', 'b'))\n    print(env.get('PATH'))\npath, env = (os.path, os.environ)\nuse()",
    "import os\ndef use():\n    print(env.copy())\n    print(list(env))\nenv = os.environ\nuse()",
    "import os\ndef use():\n    for key in env:\n        print(key)\nenv = os.environ\nuse()",
];
