#!/usr/bin/env python3
"""Find the known mistakes in a library made callable from Rust and Python, before it is built.

    python3 lint.py MODULE.cinch [CASES]

MODULE.cinch is the exports module, at the library's root beside its package.toml; CASES the
directory of its cases (cases.json and the files that names; its form is in check.py). It reads
text only: Python 3.11 or later, no Cinch, nothing built. Each finding is one line,

    RULE FILE:LINE: what is wrong; what to do

and each rule is a mistake that was made: docs/callable-lessons.md tells what it looked like
when it was met, under the rule's name. A fault cannot build, or cannot pass:

    symbol     a C symbol Stage 3 reserves
    import     a type's constructors imported as `T (..)`
    reserved   a parameter of an export named by one of Cinch's own words
    lent-out   the output buffer handed to route/lent's `lent-out` as a pointer, not an address
    form       a case that is not in the form check.py reads
    name       a case calls a function the library does not have under that name
    arguments  a case's arguments are not the ones the function takes
    answer     a case expects an answer the function cannot give
    missing    a file that a case or package.toml names is not there

A warning, printed as `warning: RULE ...`, may be meant:

    negate     a refusal code negated as `0 - code`
    uncovered  a function no case calls
    unused     a file in CASES that no case names
    notice     a licence or notice file the packages would leave out

A function no case can call is named with its reason in cases.json, beside `cases`:
`"uncovered": {"random_bytes": "its answer differs from call to call"}`.

What it cannot see: anything a type checker finds. A clean run says that none of these mistakes
is there, not that the library builds.

`faults(module, cases)` and `warnings(module, cases)` give the same lines to a program.

Exit status: 0 no fault; 1 faults; 2 the module or the cases could not be read.
"""
import json
import re
import sys
import tomllib
from pathlib import Path

EXPORT = re.compile(r'\s*foreign export ccall "([^"]*)"\s*([^:]*?)\s*:\s*(.*)')
IMPORT = re.compile(r'import\s+([\w/-]+)')
INTEGERS = {**{f'I{b}': (-(1 << b - 1), (1 << b - 1) - 1) for b in (8, 16, 32, 64)},
            **{f'U{b}': (0, (1 << b) - 1) for b in (8, 16, 32, 64)}}
INTEGERS.update(Isize=INTEGERS['I64'], Usize=INTEGERS['U64'], Bool=(0, 1))
NO_PARAMETER = ('()', 'Unit')
ANSWERS = ({'output_len', 'output_sha256'}, {'returns'}, {'error'}, {'accepted'})
STATUS = re.compile(r'(?:\[[^]]*\]\s*)?\{\s*status\s*:')
WARNINGS = ('negate', 'uncovered', 'unused', 'notice')
# Cinch's reserved words (its reference, chapter 2, "Identifiers and keywords"); no value may have such a name.
RESERVED = frozenset('''
as codata data effect export import infix infixl infixr instance module opaque signature type
case do else handle if in let letrec of resume return then where with
corec erased forall law own proof spec to
ccall component fact foreign meta prim target'''.split())
LICENCE = re.compile(r'(LICEN[CS]E|NOTICE|COPYING)', re.IGNORECASE)


def code_of(line):
    """A Cinch line without its comment; a `--` inside a string is kept."""
    return re.sub(r'("(?:\\.|[^"\\])*")|--.*', lambda m: m.group(1) or '', line)


def arrows(text):
    """The parts of a type between its top-level arrows, each as it crosses the boundary: without
    its effect row, and a refined type as its base. The driver reads a type the same way
    (project/src/exports.rs, `arrows`)."""
    parts, depth, cur = [], 0, ''
    for i, c in enumerate(text):
        if c == '>' and text[i - 1:i] == '-' and depth == 0:
            parts.append(cur[:-1])
            cur = ''
            continue
        depth += (c in '([{') - (c in ')]}')
        cur += c
    out = []
    for part in [*parts, cur]:
        p = re.sub(r'^\[[^]]*\]', '', part.strip()).strip()
        if p.startswith('{') and ':' in p:
            p = p[1:].split(':', 1)[1].split('|', 1)[0].rstrip('} ')
        out.append(' '.join(p.strip('() ').split()) or '()')
    return out


class Export:
    """One `foreign export`, and the arguments a Rust or Python caller gives it."""

    def __init__(self, line, symbol, cinch, declared, names):
        self.line, self.symbol, self.name = line, symbol, cinch.replace('-', '_')
        *params, self.result = arrows(declared)
        self.status = bool(STATUS.match(declared.rsplit('->', 1)[-1].strip()))   # accepted or refused, nothing else
        params = [p for p in params if p not in NO_PARAMETER]
        names = names if len(names) >= len(params) else [f'a{i}' for i in range(len(params))]
        self.reserved = [n for n in names if n in RESERVED]
        self.args, self.lends, i = [], False, 0   # args: (name, 'bytes', an integer type, or another)
        while i < len(params):
            pointer = params[i] == 'RawPtr U8' and params[i + 1:i + 2] and params[i + 1] in INTEGERS and params[i + 1] != 'Bool'
            if pointer and names[i:i + 2] == ['out', 'cap']:
                self.lends = True
            elif pointer or params[i] == 'Bytes':
                self.args.append((names[i], 'bytes'))
            else:
                self.args.append((names[i], params[i]))
            i += 2 if pointer else 1

    def answers(self):
        """The answers a case may expect of it, as the keys that state one."""
        if self.lends:
            return [ANSWERS[0], ANSWERS[2]]
        if self.status:
            return [ANSWERS[3], ANSWERS[2]]
        return [ANSWERS[0]] if self.result == 'Bytes' else [ANSWERS[1]] if self.result in INTEGERS else []

    def signature(self):
        return f'{self.name}({", ".join(f"{n}: {k}" for n, k in self.args)})'


def exports(lines):
    """Every `foreign export` of a module's lines."""
    found = []
    for n, line in enumerate(lines, 1):
        if m := EXPORT.match(code_of(line)):
            symbol, cinch, declared = m.groups()
            first = next((words for text in lines if (words := code_of(text).split()) and words[0] == cinch and '=' in words), None)
            names = first[1:first.index('=')] if first else []
            found.append(Export(n, symbol, cinch, declared, [w.replace('-', '_') for w in names]))
    return found


def module_faults(path, lines, found):
    for e in found:
        if e.symbol.startswith(('llvm.', 'cinch.')) or (e.symbol.startswith('cinch_') and not e.symbol.startswith('cinch_export_')):
            yield (f'symbol {path}:{e.line}: Stage 3 reserves the prefix of "{e.symbol}"; give it one of the library\'s own '
                   f'(callers in Rust and Python see `{e.name}`, not the symbol)')
        for word in e.reserved:
            yield f'reserved {path}:{e.line}: `{word}` is one of Cinch\'s own words, so no parameter of `{e.name}` can have it; choose another name'
    # A call's arguments may stand on the indented lines after it.
    for n, line in enumerate(lines, 1):
        code = code_of(line)
        if '(..)' in code.replace(' ', '') and in_import(lines, n):
            yield f'import {path}:{n}: Stage 3 does not take `T (..)` in an import; name each constructor beside the type'
        if re.search(r'(?<![\w)\]] )(?<![\w-])0 - ', code):
            yield f'negate {path}:{n}: I64 has `-` only where an instance of Sub is in scope; `wrapping-sub-i64 0 (code)`, from data/machine, needs none'
        if re.search(r'(?<![\w/-])(?:lent/)?lent-out\b', code) and not code.startswith(('import', 'export')):
            call = ' '.join([code, *(code_of(more) for more in lines[n:n + 3] if more.startswith((' ', '\t')))])
            if 'lent-at' not in call:
                yield f'lent-out {path}:{n}: `lent-out` takes the address of the output buffer; write `lent-out b (lent-at out) cap`'


def in_import(lines, n):
    """Whether line `n` belongs to an `import`, whose list may run on over indented lines."""
    while n > 1 and lines[n - 1].startswith((' ', '\t', ')')):
        n -= 1
    return lines[n - 1].startswith('import')


def argument_faults(export, args):
    if len(args) != len(export.args):
        yield f'{export.signature()} takes {len(export.args)} arguments, the case gives {len(args)}'
        return
    for given, (name, kind) in zip(args, export.args, strict=True):
        if isinstance(given, dict):
            if kind != 'bytes':
                yield f'{name} is {kind}, the case gives bytes'
        elif kind == 'bytes':
            yield f'{name} is a byte string, the case gives {given!r}; write {{"file": ...}} or {{"hex": ...}}'
        elif kind not in INTEGERS:
            yield f'{name} is {kind}, which no case can give'
        elif not INTEGERS[kind][0] <= int(given) <= INTEGERS[kind][1]:
            yield f'{name}: {given} does not fit {kind}'


def form_faults(case):
    """What keeps check.py from reading a case."""
    if 'input' in case or 'inputs' in case:
        yield 'the bytes go in `args`, in the order a caller gives them: {"file": NAME} or {"hex": ...}'
        return
    if not isinstance(case.get('args'), list):
        yield 'no `args` list'
        return
    for a in case['args']:
        if isinstance(a, dict):
            good = ((set(a) == {'file'} and isinstance(a['file'], str))
                    or (set(a) == {'hex'} and re.fullmatch(r'(?:[0-9a-fA-F]{2})*', str(a['hex']))))
        else:
            good = isinstance(a, int)
        if not good:
            yield f'{json.dumps(a)} is not an argument: {{"file": NAME}}, {{"hex": BYTES}}, an integer, true or false'
    if sum(keys <= set(case) for keys in ANSWERS) != 1:
        yield 'one answer is needed: `output_len` with `output_sha256`, `returns`, `"accepted": true`, or `error`'


def together(faults):
    """One line for each (rule, what is wrong) of (rule, place, what is wrong), at its first place."""
    places = {}
    for rule, at, wrong in faults:
        places.setdefault((rule, wrong), []).append(at)
    for (rule, wrong), at in places.items():
        yield f'{rule} {at[0]}: ' + (f'(and {len(at) - 1} more) ' if at[1:] else '') + wrong


def case_faults(folder, module, found):
    """(rule, place, what is wrong) for the cases, the functions no case calls, and the files."""
    path = folder / 'cases.json'
    text = path.read_text()
    doc, lines = json.loads(text), text.splitlines()
    by_name = {e.name: e for e in found}
    called, used = set(), set()
    for case in doc['cases']:
        name = case.get('name', '?')
        at = f'{path}:{next((n for n, line in enumerate(lines, 1) if json.dumps(name) in line), 1)}: {name}'
        used |= {a['file'] for a in case.get('args') or [] if isinstance(a, dict) and isinstance(a.get('file'), str)}
        called.add(case.get('export'))
        wrong = list(form_faults(case))
        yield from (('form', at, w) for w in wrong)
        export = by_name.get(case.get('export'))
        if export is None:
            symbol = next((e for e in found if e.symbol.endswith(str(case.get('export')))), None)
            yield ('name', at, f'no function {case.get("export")!r}; '
                   + (f'the symbol "{symbol.symbol}" is called `{symbol.name}`, after its Cinch name' if symbol
                      else f'the library has {", ".join(sorted(by_name)) or "none"}'))
        elif not wrong:
            yield from (('arguments', at, w) for w in argument_faults(export, case['args']))
            if not any(keys <= set(case) for keys in export.answers()):
                yield 'answer', at, f'{export.name} gives {gives(export)}'
    excused = doc.get('uncovered', {})
    for e in found:
        if e.name not in called and not excused.get(e.name):
            yield 'uncovered', f'{module}:{e.line}', f'no case calls `{e.name}`; add one, or say why not under `uncovered` in {path}'
    for name in sorted(set(excused) & called | set(excused) - set(by_name)):
        yield 'uncovered', f'{path}:1', f'`{name}` is listed as uncovered, and ' + ('a case calls it' if name in called else 'is not a function')
    held = {p.relative_to(folder).as_posix() for p in folder.rglob('*') if p.is_file()} - {'cases.json', 'result.json'}
    yield from (('missing', f'{path}:1', f'names {f}, which is not there') for f in sorted(used - held))
    yield from (('unused', f'{path}:1', f'{f} is beside it and no case names it') for f in sorted(held - used))


def gives(export):
    answers = export.answers()
    if not answers:
        return f'{export.result}, which no case can state'
    return ' or '.join({'output_len': 'bytes (`output_len`, `output_sha256`)', 'returns': 'a number (`returns`)', 'accepted': 'accepted (`"accepted": true`)',
                        'error': 'a refusal (`error`)'}[min(keys)] for keys in answers)


def reached(root, module):
    """The library's own modules that `module` imports, itself first, as paths under `root`."""
    seen, todo = [], [module]
    while todo:
        path = todo.pop()
        if path not in seen and (root / path).is_file():
            seen.append(path)
            todo += [f'{m.group(1)}.cinch' for line in (root / path).read_text().splitlines() if (m := IMPORT.match(line))]
    return seen


def notice_faults(root, module):
    """Licence and notice files at the root, or beside a module the library is made of, that
    package.toml does not name."""
    manifest = root / 'package.toml'
    if not manifest.is_file():   # used from its own tree, and never packaged
        return
    doc = tomllib.loads(manifest.read_text())
    named = [f for f in [doc.get('license-file'), *doc.get('publish', {}).get('notices', [])] if f]
    yield from (f'missing {manifest}:1: names {f}, which is not there' for f in named if not (root / f).is_file())
    folders = sorted({(root / m).parent for m in reached(root, module)})
    for f in sorted(p for d in folders for p in d.iterdir() if p.is_file() and LICENCE.match(p.name)):
        if (rel := f.relative_to(root).as_posix()) not in named:
            yield f'notice {manifest}:1: {rel} would not travel with the packages; add it to `notices` under [publish]'


def findings(module, folder=None):
    """Every finding for an exports module and its cases, as lines; the first word is its rule."""
    lines = module.read_text().splitlines()
    found = exports(lines)
    if not found:
        raise ValueError(f'{module}: no `foreign export ccall "symbol" name: Type` line')
    out = list(module_faults(module, lines, found))
    if folder:
        out += together(case_faults(folder, module, found))
    return [*out, *notice_faults(module.parent, module.name)]


def faults(module, folder=None):
    """The findings that cannot build or cannot pass."""
    return [line for line in findings(module, folder) if line.split()[0] not in WARNINGS]


def warnings(module, folder=None):
    """The findings that may be meant."""
    return [line for line in findings(module, folder) if line.split()[0] in WARNINGS]


def main():
    if len(sys.argv) not in (2, 3) or sys.argv[1].startswith('-'):
        print(__doc__)
        return 0 if sys.argv[1:] in (['-h'], ['--help']) else 2
    given = [Path(a) for a in sys.argv[1:]]
    try:
        wrong, doubtful = faults(*given), warnings(*given)
    except (OSError, ValueError, KeyError) as e:
        print(f'lint.py: {e}', file=sys.stderr)
        return 2
    for line in [*wrong, *(f'warning: {w}' for w in doubtful)]:
        print(line)
    return 1 if wrong else 0


if __name__ == '__main__':
    sys.exit(main())
