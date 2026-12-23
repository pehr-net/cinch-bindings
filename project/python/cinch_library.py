"""A Cinch library as a Python module.

This file is the same in every wheel `cinch-project --route python` builds: it is the
package's `__init__.py`, copied from cinch-arrow's `project/python/cinch_library.py`. It
loads the library beside it and binds each export the library's `exports.json` names, also
beside it, which the driver wrote from the program's own `foreign export` declarations. So
`import cinch_arrow; cinch_arrow.sum(path)` calls the Cinch function `sum` with nothing
written per library.

Each export becomes a function named as the Cinch function, hyphens as underscores. An
argument of kind `bytes` (a `RawPtr U8` and the integer after it, its length) takes `bytes`,
a `str` (passed as UTF-8) or a path (`os.fsencode`); a number takes an `int` or a `float` as
its C type does; a pointer takes an address. The memory a call lends is read during the call
only, which is the rule an export keeps (cinch-arrow's project/README.md, "Library mode").
ctypes releases the GIL around each call, and an export may be called from several threads.
"""

import ctypes
import inspect
import json
import os
import pathlib

_HERE = pathlib.Path(__file__).resolve().parent
_C = {
    'i8': ctypes.c_int8, 'i16': ctypes.c_int16, 'i32': ctypes.c_int32, 'i64': ctypes.c_int64,
    'u8': ctypes.c_uint8, 'u16': ctypes.c_uint16, 'u32': ctypes.c_uint32, 'u64': ctypes.c_uint64,
    'f32': ctypes.c_float, 'f64': ctypes.c_double, 'ptr': ctypes.c_void_p, 'void': None,
}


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

    def call(*values):
        if len(values) != len(args):
            raise TypeError(f"{export['name']}() takes {len(args)} arguments ({len(values)} given)")
        words = []
        for arg, value in zip(args, values):
            if arg['kind'] == 'bytes':
                raw = _as_bytes(value)
                words += [raw, len(raw)]
            else:
                words.append(value)
        return entry(*words)

    call.__name__ = call.__qualname__ = export['name']
    call.__doc__ = (f"Cinch `{export['cinch']}: {export['type']}`, "
                    f"C symbol `{export['symbol']}`.")
    call.__signature__ = inspect.Signature(
        [inspect.Parameter(a['name'], inspect.Parameter.POSITIONAL_ONLY) for a in args])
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
