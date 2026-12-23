"""A Cinch library as a Python module.

This file is the same in every wheel `cinch-project --route python` builds: it is the
package's `__init__.py`, copied from cinch-bindings' `project/python/cinch_library.py`. It
loads the library beside it and binds each export the library's `exports.json` names, also
beside it, which the driver wrote from the program's own `foreign export` declarations. So
`import cinch_arrow; cinch_arrow.sum(path)` calls the Cinch function `sum` with nothing
written per library.

Each export becomes a function named as the Cinch function, hyphens as underscores, its
arguments by position or by the Cinch parameter's name (hyphens as underscores). An argument
of kind `bytes` (a `RawPtr U8` and the integer after it, its length) takes `bytes`, a
`bytearray`, a `str` (passed as UTF-8) or a path (`os.fsencode`); an integer takes an `int`
(or a `bool`) in its C type's range, else OverflowError, and refuses a `float` (TypeError); a
float takes an `int` or a `float`; a pointer takes an address. docs/route-types.md in
cinch-arrow lists every type. The memory a call lends is read during the call
only, which is the rule an export keeps (cinch-bindings' project/README.md, "Library mode").
ctypes releases the GIL around each call, and an export may be called from several threads.
"""

import ctypes
import inspect
import json
import operator
import os
import pathlib

_HERE = pathlib.Path(__file__).resolve().parent
_C = {
    'i8': ctypes.c_int8, 'i16': ctypes.c_int16, 'i32': ctypes.c_int32, 'i64': ctypes.c_int64,
    'u8': ctypes.c_uint8, 'u16': ctypes.c_uint16, 'u32': ctypes.c_uint32, 'u64': ctypes.c_uint64,
    'f32': ctypes.c_float, 'f64': ctypes.c_double, 'ptr': ctypes.c_void_p, 'void': None,
}


# The range of each integer C type: ctypes itself truncates a value that does not fit.
_RANGE = {c: (-(1 << (b - 1)), (1 << (b - 1)) - 1) for c, b in (('i8', 8), ('i16', 16), ('i32', 32), ('i64', 64))}
_RANGE.update({c: (0, (1 << b) - 1) for c, b in (('u8', 8), ('u16', 16), ('u32', 32), ('u64', 64))})


def _integer(name, kind, value):
    n = operator.index(value)
    low, high = _RANGE[kind]
    if not low <= n <= high:
        raise OverflowError(f'{name}: {n} does not fit {kind} ({low} to {high})')
    return n


def _as_bytes(value):
    if isinstance(value, bytes):
        return value
    if isinstance(value, str):
        return value.encode()
    if isinstance(value, os.PathLike):
        return os.fsencode(value)
    return bytes(memoryview(value))


def _unsupported(export):
    def refuse(*_args, **_kwargs):
        raise TypeError(f"{export['name']}: Cinch type {export['type']} has a parameter or result "
                        'that no route passes yet')
    return refuse


def _bind(library, export):
    params = export['params']
    if any(p['c'] is None for p in params) or export['result']['c'] is None:
        return _unsupported(export)
    entry = getattr(library, export['symbol'])
    entry.argtypes = [_C[p['c']] for p in params]
    entry.restype = _C[export['result']['c']]
    args = export['args']

    signature = inspect.Signature(
        [inspect.Parameter(a['name'], inspect.Parameter.POSITIONAL_OR_KEYWORD) for a in args])

    def call(*values, **keywords):
        try:
            bound = signature.bind(*values, **keywords)
        except TypeError as e:
            raise TypeError(f"{export['name']}(): {e}") from None
        words = []
        for arg, value in zip(args, bound.args):
            if arg['kind'] == 'bytes':
                raw = _as_bytes(value)
                words += [raw, len(raw)]
            elif arg['kind'] in _RANGE:
                words.append(_integer(export['name'], arg['kind'], value))
            else:
                words.append(value)
        return entry(*words)

    call.__name__ = call.__qualname__ = export['name']
    call.__doc__ = (f"Cinch `{export['cinch']}: {export['type']}`, "
                    f"C symbol `{export['symbol']}`.")
    call.__signature__ = signature
    return call


def _load(namespace):
    manifest = json.loads((_HERE / 'exports.json').read_text())
    library = ctypes.CDLL(str(_HERE / manifest['shared']))
    names = []
    for export in manifest['exports']:
        namespace[export['name']] = _bind(library, export)
        names.append(export['name'])
    namespace['__all__'] = names


_load(globals())
