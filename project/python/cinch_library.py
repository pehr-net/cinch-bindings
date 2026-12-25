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
`bytearray` or another object with the buffer protocol, and refuses a `str` or a path with
TypeError, so a file's name is never read as its contents. A parameter named `path`, or ending
in `-path`, is a file's name: it takes a `str` or an `os.PathLike` too (`os.fsencode`). One named
`text` or `name`, or ending so, takes a `str` too, passed as UTF-8. An integer takes an `int`
(or a `bool`) in its C type's range, else OverflowError, and refuses a `float` (TypeError); a
float takes an `int` or a `float`; a pointer takes an address. A `Bytes` result comes back
as `bytes`: the call copies the contents out and releases the library's value before it
returns. An export ending in a buffer the caller lends, a `RawPtr U8` named `out` and the
integer `cap` after it, returns `bytes` too: the loader lends the buffer, sized from the
call's byte-string arguments and lent again at the size the export asks for when it was too
small, and raises CinchError with the export's code when it returns a negative number. An export whose
result is `{ status: I64 | status <= 0 }` returns None for 0 and raises the same way. Under
`CINCH_LEAK_CHECK=1` the library's leak check runs when the interpreter exits
and writes its `cinch-leak:` line to stderr. docs/route-types.md in
cinch-arrow lists every type. The memory a call lends is read during the call
only, which is the rule an export keeps (cinch-bindings' project/README.md, "Library mode").
ctypes releases the GIL around each call, and an export may be called from several threads.
"""

import atexit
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
    'bool': ctypes.c_bool,
}


# The range of each integer C type: ctypes itself truncates a value that does not fit.
_RANGE = {c: (-(1 << (b - 1)), (1 << (b - 1)) - 1) for c, b in (('i8', 8), ('i16', 16), ('i32', 32), ('i64', 64))}
_RANGE.update({c: (0, (1 << b) - 1) for c, b in (('u8', 8), ('u16', 16), ('u32', 32), ('u64', 64))})


class CinchError(Exception):
    """An export refused its arguments: `code` is the number it returned, negated, which the
    library's documentation explains."""

    def __init__(self, name, code):
        super().__init__(f'{name}: refused, code {code}')
        self.code = code


def _integer(name, kind, value):
    n = operator.index(value)
    low, high = _RANGE[kind]
    if not low <= n <= high:
        raise OverflowError(f'{name}: {n} does not fit {kind} ({low} to {high})')
    return n


def _as_bytes(name, parameter, value):
    """The `bytes` lent for an argument. A subclass is copied: its `__len__` may say other than
    the buffer ctypes passes."""
    if isinstance(value, (str, os.PathLike)):
        role = parameter.rsplit('_', 1)[-1]
        if role == 'path':
            value = os.fsencode(value)
        elif role in ('text', 'name') and isinstance(value, str):
            value = value.encode()
        else:
            raise TypeError(f'{name}(): {parameter} must be a bytes-like object, not {type(value).__name__}')
    return value if type(value) is bytes else memoryview(value).tobytes()


def _unsupported(export):
    def refuse(*_args, **_kwargs):
        raise TypeError(f"{export['name']}: Cinch type {export['type']} has a parameter or result "
                        'that no route passes yet')
    return refuse


def _bytes_reader(library, runtime):
    """Copy out and release a `Bytes` handle, through the entry points the manifest names."""
    length, data, drop = (getattr(library, runtime[k]) for k in ('bytes_len', 'bytes_data', 'drop'))
    length.argtypes = data.argtypes = drop.argtypes = [ctypes.c_int64]
    length.restype = data.restype = ctypes.c_int64
    drop.restype = None

    def read(handle):
        try:
            n = length(handle)   # may pass 2 GiB, which ctypes.string_at's C int does not hold
            return bytes((ctypes.c_char * n).from_address(data(handle))) if n else b''
        finally:
            drop(handle)
    return read


def _bind(library, export, read_bytes):
    params = export['params']
    if any(p['c'] is None for p in params) or export['result']['c'] is None:
        return _unsupported(export)
    entry = getattr(library, export['symbol'])
    entry.argtypes = [_C[p['c']] for p in params]
    returns_bytes = export['result']['c'] == 'bytes'
    entry.restype = ctypes.c_int64 if returns_bytes else _C[export['result']['c']]
    out = next((a for a in export['args'] if a['kind'] == 'out'), None)
    args = [a for a in export['args'] if a['kind'] != 'out']

    signature = inspect.Signature(
        [inspect.Parameter(a['name'], inspect.Parameter.POSITIONAL_OR_KEYWORD) for a in args])

    def call(*values, **keywords):
        try:
            bound = signature.bind(*values, **keywords)
        except TypeError as e:
            raise TypeError(f"{export['name']}(): {e}") from None
        words = [None] * len(params)
        lent = 0
        for arg, value in zip(args, bound.args):
            at = arg['params']
            if arg['kind'] == 'bytes':
                raw = _as_bytes(export['name'], arg['name'], value)
                words[at[0]], words[at[1]] = raw, len(raw)
                lent += len(raw)
            elif arg['kind'] in _RANGE:
                words[at[0]] = _integer(export['name'], arg['kind'], value)
            elif arg['kind'] == 'bool':
                if not isinstance(value, bool):
                    raise TypeError(f"{export['name']}(): {arg['name']} must be a bool, "
                                    f"not {type(value).__name__}")
                words[at[0]] = value
            else:
                words[at[0]] = value
        if out is None:
            result = entry(*words)
            if export.get('status'):   # 0 is accepted, a negative number the refusal's code
                if result:
                    raise CinchError(export['name'], -result)
                return None
            return read_bytes(result) if returns_bytes else result
        # The export says how much room its result needs when the buffer is too small.
        cap = 4 * lent + 256
        while True:
            buffer = ctypes.create_string_buffer(cap)
            words[out['params'][0]], words[out['params'][1]] = buffer, cap
            n = entry(*words)
            if n < 0:
                raise CinchError(export['name'], -n)
            if n <= cap:
                return buffer.raw[:n]
            cap = n

    call.__name__ = call.__qualname__ = export['name']
    call.__doc__ = (f"Cinch `{export['cinch']}: {export['type']}`, "
                    f"C symbol `{export['symbol']}`.")
    call.__signature__ = signature
    return call


def _load(namespace):
    manifest = json.loads((_HERE / 'exports.json').read_text())
    library = ctypes.CDLL(str(_HERE / manifest['shared']))
    runtime = manifest.get('runtime', {})
    read_bytes = _bytes_reader(library, runtime) if 'drop' in runtime else None
    if 'leak_check' in runtime and os.environ.get('CINCH_LEAK_CHECK') == '1':
        check = getattr(library, runtime['leak_check'])
        check.argtypes, check.restype = [ctypes.c_int64], ctypes.c_int64
        atexit.register(check, 0)
    namespace['CinchError'] = CinchError
    names = []
    for export in manifest['exports']:
        namespace[export['name']] = _bind(library, export, read_bytes)
        names.append(export['name'])
    namespace['__all__'] = names


_load(globals())
