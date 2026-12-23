"""Describe a Python package's public API as JSON, for cinch-describe.

    python3 -I describe.py NAME [VERSION] [PATH]

Imports NAME (from PATH first, an unpacked wheel, when given) and writes to stdout every public
function, class, method, property and constant it holds, each with its signature and its
docstring as its authors wrote it. Importing runs the package's code, so this runs where a
build does: on the VM, in the build sandbox, never on a workstation.

A signature comes from the first of these that has one: `inspect.signature` (which reads a
compiled function's `__text_signature__`), then the package's own `.pyi` stubs, then
typeshed's (`types-NAME`, unpacked beside the package). An annotation is passed on as text,
`typing` spelled as Python 3.10 spells it (`int | None`), so cinch-describe reads one grammar.
Each item says where its signature came from.

Public is `__all__` where the module has it, else every name not starting `_` that the
package itself defines (a name imported from another package is that package's API)."""
import ast
import importlib
import importlib.metadata
import inspect
import json
import pathlib
import sys
import typing

KINDS = {
    inspect.Parameter.POSITIONAL_ONLY: 'positional_only',
    inspect.Parameter.POSITIONAL_OR_KEYWORD: 'positional_or_keyword',
    inspect.Parameter.VAR_POSITIONAL: 'var_positional',
    inspect.Parameter.KEYWORD_ONLY: 'keyword_only',
    inspect.Parameter.VAR_KEYWORD: 'var_keyword',
}


def text(annotation):
    """An annotation as source text, or None when there is none."""
    if annotation is inspect.Parameter.empty or annotation is inspect.Signature.empty:
        return None
    if isinstance(annotation, str):
        return annotation
    if annotation is type(None):
        return 'None'
    if isinstance(annotation, type) and not typing.get_args(annotation):
        mod = annotation.__module__
        return annotation.__qualname__ if mod in ('builtins', '') else f'{mod}.{annotation.__qualname__}'
    origin, args = typing.get_origin(annotation), typing.get_args(annotation)
    if origin is typing.Union or (origin is not None and getattr(origin, '__name__', '') == 'UnionType'):
        return ' | '.join(text(a) for a in args)
    if origin is not None and args:
        name = text(origin) or repr(origin)
        return f'{name}[{", ".join(text(a) if a is not Ellipsis else "..." for a in args)}]'
    return inspect.formatannotation(annotation)


class Stubs:
    """The `.pyi` files beside a module or in a `*-stubs` package, parsed but never run: a
    function's parameters and annotations, by qualified name within its module."""

    def __init__(self, roots):
        self.roots = [pathlib.Path(r) for r in roots]
        self.parsed = {}

    def file(self, module):
        parts = module.split('.')
        for root in self.roots:
            for top in (parts[0], parts[0] + '-stubs'):
                base = root.joinpath(top, *parts[1:])
                for p in (base / '__init__.pyi', base.with_suffix('.pyi')):
                    if p.is_file():
                        return p
        return None

    def functions(self, module):
        if module not in self.parsed:
            found, p = {}, self.file(module)
            if p:
                tree = ast.parse(p.read_text(encoding='utf-8'))

                def walk(body, prefix):
                    for node in body:
                        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                            found.setdefault(prefix + node.name, node)
                        elif isinstance(node, ast.ClassDef):
                            walk(node.body, prefix + node.name + '.')
                walk(tree.body, '')
            self.parsed[module] = (found, p)
        return self.parsed[module]

    def signature(self, module, qualname):
        """(params, returns, stub file) for the function, or None."""
        found, p = self.functions(module)
        node = found.get(qualname)
        if node is None:
            return None
        a, params = node.args, []
        unparse = lambda n: ast.unparse(n) if n is not None else None
        positional = a.posonlyargs + a.args
        defaults = [None] * (len(positional) - len(a.defaults)) + a.defaults
        for i, (arg, default) in enumerate(zip(positional, defaults)):
            kind = 'positional_only' if i < len(a.posonlyargs) else 'positional_or_keyword'
            params.append({'name': arg.arg, 'kind': kind, 'annotation': unparse(arg.annotation), 'default': unparse(default)})
        if a.vararg:
            params.append({'name': a.vararg.arg, 'kind': 'var_positional', 'annotation': unparse(a.vararg.annotation), 'default': None})
        for arg, default in zip(a.kwonlyargs, a.kw_defaults):
            params.append({'name': arg.arg, 'kind': 'keyword_only', 'annotation': unparse(arg.annotation), 'default': unparse(default)})
        if a.kwarg:
            params.append({'name': a.kwarg.arg, 'kind': 'var_keyword', 'annotation': unparse(a.kwarg.annotation), 'default': None})
        return params, unparse(node.returns), p


def signature_of(obj, module, qualname, stubs):
    """The item's parameters, result and where they came from."""
    try:
        sig = inspect.signature(obj)
    except (TypeError, ValueError):
        sig = None
    params = None
    if sig is not None:
        params = [{'name': p.name, 'kind': KINDS[p.kind], 'annotation': text(p.annotation),
                   'default': None if p.default is inspect.Parameter.empty else repr(p.default)}
                  for p in sig.parameters.values()]
        returns = text(sig.return_annotation)
        source = 'text_signature' if getattr(obj, '__text_signature__', None) else 'inspect'
    # A stub's annotations are the authors' types where the code has none.
    annotated = params is not None and (returns or any(p['annotation'] for p in params))
    if not annotated:
        stub = stubs.signature(module, qualname)
        if stub:
            stub_params, stub_returns, path = stub
            if params is not None and [p['name'] for p in params] != [p['name'] for p in stub_params]:
                stub_params = None
            if stub_params is not None:
                return stub_params, stub_returns, f'stub {path.name}'
    if params is None:
        return None, None, 'none'
    return params, returns, source


def doc(obj):
    d = inspect.getdoc(obj)
    return d.strip() if d else None


def public(module, package):
    names = getattr(module, '__all__', None)
    if names is not None:
        return list(names)
    out = []
    for name, value in vars(module).items():
        if name.startswith('_'):
            continue
        home = getattr(value, '__module__', None) if not inspect.ismodule(value) else value.__name__
        if inspect.ismodule(value):
            if value.__name__.startswith(package + '.'):
                out.append(name)
        elif home is None or home == package or str(home).startswith(package + '.'):
            out.append(name)
    return out


def describe(name, version, path, stub_roots):
    if path:
        sys.path.insert(0, path)
    module = importlib.import_module(name)
    package = name.split('.')[0]
    stubs = Stubs(stub_roots + [p for p in sys.path if p and pathlib.Path(p).is_dir()])
    items = []
    described = {}   # id of each class described, to its public name

    def function(obj, kind, qual, symbol, home):
        params, returns, source = signature_of(obj, home, qual, stubs)
        # A parameter named `_x` with a default is the implementation's own (json's `_w`), and
        # its default's repr may name a memory address.
        if params:
            params = [p for p in params if not (p['name'].startswith('_') and p['default'] is not None)]
        items.append({'kind': kind, 'name': qual, 'symbol': symbol, 'params': params, 'returns': returns,
                      'signature': source, 'doc': doc(obj)})

    for attr in public(module, package):
        try:
            value = getattr(module, attr)
        except AttributeError:
            continue
        home = getattr(value, '__module__', None) or name
        if inspect.ismodule(value):
            items.append({'kind': 'module', 'name': attr, 'symbol': value.__name__, 'doc': doc(value)})
        elif inspect.isclass(value) and id(value) in described:
            items.append({'kind': 'alias', 'name': attr, 'symbol': f'{name}.{attr}', 'doc': None,
                          'value': f'{name}.{described[id(value)]}'})
        elif inspect.isclass(value):
            described[id(value)] = attr
            start = len(items)
            items.append({'kind': 'class', 'name': attr, 'symbol': f'{name}.{attr}', 'doc': doc(value),
                          'bases': [text(b) for b in value.__bases__ if b is not object]})
            if issubclass(value, BaseException):
                continue
            function(value, 'constructor', f'{value.__qualname__}', f'{name}.{attr}', home)
            items[-1]['name'] = attr
            for member, raw in vars(value).items():
                if member.startswith('_'):
                    continue
                qual = f'{value.__qualname__}.{member}'
                if isinstance(raw, (staticmethod, classmethod)):
                    function(getattr(value, member), 'static' if isinstance(raw, staticmethod) else 'classmethod',
                             qual, f'{name}.{attr}.{member}', home)
                elif isinstance(raw, property):
                    ret = None
                    if raw.fget is not None:
                        try:
                            ret = text(inspect.signature(raw.fget).return_annotation)
                        except (TypeError, ValueError):
                            pass
                    items.append({'kind': 'property', 'name': qual, 'symbol': f'.{member}', 'params': [],
                                  'returns': ret, 'signature': 'inspect' if ret else 'none', 'doc': doc(raw)})
                elif callable(raw):
                    function(raw, 'method', qual, f'.{member}', home)
            for item in items[start:]:
                if item['kind'] in ('method', 'property') and item['name'].startswith(value.__qualname__ + '.'):
                    item['name'] = attr + item['name'][len(value.__qualname__):]
        elif callable(value):
            function(value, 'function', getattr(value, '__qualname__', attr), f'{name}.{attr}', home)
            items[-1]['name'] = attr
        else:
            items.append({'kind': 'constant', 'name': attr, 'symbol': f'{name}.{attr}', 'returns': text(type(value)),
                          'doc': None, 'value': repr(value)[:200]})
    if version is None and package not in sys.stdlib_module_names:
        try:
            version = importlib.metadata.version(package)
        except importlib.metadata.PackageNotFoundError:
            version = getattr(module, '__version__', None)
    stdlib = package in sys.stdlib_module_names
    if stdlib:
        # A standard-library module's own `__version__` (json's 2.0.9) is not what a program
        # depends on; the Python release is.
        version = f'python{sys.version_info.major}.{sys.version_info.minor}'
    if stdlib:
        where = 'standard library'
    elif path:
        where = f'wheel {pathlib.Path(path).name} (unpacked from PyPI, not installed)'
    else:
        where = 'package installed on the host'

    return {'registry': 'pypi', 'name': name, 'version': version or 'unknown', 'source': where,
            'python': sys.version.split()[0], 'doc': doc(module), 'items': items}


if __name__ == '__main__':
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    name = args[0]
    version = args[1] if len(args) > 1 and args[1] != '-' else None
    path = args[2] if len(args) > 2 and args[2] != '-' else None
    roots = [path] if path else []
    json.dump(describe(name, version, path, roots), sys.stdout, indent=1)
    sys.stdout.write('\n')
