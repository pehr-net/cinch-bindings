#!/usr/bin/env python3
"""lint.py's rules, each on the mistake it is for: python3 project/cases/test_lint.py"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import lint

UNPACK = 'RawPtr U8 -> I64 -> I64 -> RawPtr U8 -> I64 -> [IO] I64'
MODULE = f"""import codec/block (block-unpack)
import route/lent (lent-at, lent-bytes, lent-out)

unpack: {UNPACK}
unpack input len max-out out cap = case block-unpack max-out (lent-bytes input len) of
  Ok b -> lent-out b (lent-at out) cap
  Err c -> wrapping-sub-i64 0 c

is-packed: RawPtr U8 -> I64 -> Bool
is-packed input len = True

foreign export ccall "cdc_unpack" unpack: {UNPACK}
foreign export ccall "cdc_is_packed" is-packed: RawPtr U8 -> I64 -> Bool   -- the header alone
"""
GOOD = [
    {'name': 'whole', 'export': 'unpack', 'args': [{'file': 'a.bin'}, -1], 'output_len': 0, 'output_sha256': 'e3b0'},
    {'name': 'cut', 'export': 'unpack', 'args': [{'hex': '00ff'}, 10], 'error': 2},
    {'name': 'asked', 'export': 'is_packed', 'args': [{'hex': ''}], 'returns': True},
]
MANIFEST = 'license-file = "LICENSE"\n[publish]\nnotices = ["NOTICE"]\n'


class Lint(unittest.TestCase):
    def found(self, module=MODULE, cases=GOOD, manifest=MANIFEST, files=(), **doc):
        """The findings for a library that is right but for what is given."""
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for f in ('codec', 'cases'):
                (root / f).mkdir()
            for f in ('LICENSE', 'NOTICE', 'codec/block.cinch', 'cases/a.bin', *files):
                (root / f).write_text('')
            (root / 'codec.cinch').write_text(module)
            (root / 'package.toml').write_text(manifest)
            (root / 'cases/cases.json').write_text(json.dumps({'cases': cases, **doc}, indent=1))
            return [line.replace(f'{d}/', '') for line in lint.findings(root / 'codec.cinch', root / 'cases')]

    def one(self, rule, text, **changed):
        found = self.found(**changed)
        self.assertEqual(len(found), 1, found)
        self.assertTrue(found[0].startswith(f'{rule} '), found)
        self.assertIn(text, found[0])

    def case(self, i, **changed):
        return [{**c, **changed} if n == i else c for n, c in enumerate(GOOD)]

    def test_a_library_that_is_right(self):
        self.assertEqual(self.found(), [])

    def test_accepted_or_refused(self):
        module = MODULE.replace('RawPtr U8 -> I64 -> Bool', 'RawPtr U8 -> I64 -> { status: I64 | status <= 0 }')
        self.assertEqual(self.found(module=module, cases=[*GOOD[:2],
                         {'name': 'yes', 'export': 'is_packed', 'args': [{'hex': ''}], 'accepted': True},
                         {'name': 'no', 'export': 'is_packed', 'args': [{'hex': ''}], 'error': 1}]), [])
        self.one('answer', 'accepted', module=module)

    def test_symbol(self):
        self.one('symbol', 'codec.cinch:12: ', module=MODULE.replace('cdc_unpack', 'cinch_unpack'))
        self.assertEqual(self.found(module=MODULE.replace('cdc_unpack', 'cinch_export_unpack')), [])

    def test_lent_out(self):
        self.one('lent-out', 'codec.cinch:6: ', module=MODULE.replace('(lent-at out)', 'out'))
        self.assertEqual(self.found(module=MODULE.replace('lent-out b (lent-at out) cap', 'lent-out b\n    (lent-at out) cap')), [])

    def test_import(self):
        listed = MODULE.replace('(block-unpack)', '(\n  Fault (..), block-unpack)')
        self.one('import', 'codec.cinch:2: ', module=listed)
        self.assertEqual(self.found(module=MODULE.replace('\nunpack:', '\nexport Fault (..)\n\nunpack:', 1)), [])

    def test_negate(self):
        self.one('negate', 'codec.cinch:7: ', module=MODULE.replace('wrapping-sub-i64 0 c', '0 - c'))
        self.assertEqual(self.found(module=MODULE.replace('wrapping-sub-i64 0 c', '10 - c')), [])

    def test_reserved(self):
        self.one('reserved', '`signature` is one of', module=MODULE.replace('unpack input', 'unpack signature'))

    def test_form(self):
        old = {'name': 'old', 'export': 'unpack', 'input': 'a.bin', 'args': [-1], 'error': 1}
        self.one('form', '(and 1 more) the bytes go in `args`', cases=[*GOOD, old, {**old, 'name': 'older'}])
        self.one('form', 'is not an argument', cases=self.case(1, args=[{'hex': '0'}, 10]))
        self.one('form', 'one answer is needed', cases=self.case(1, returns=1))

    def test_name(self):
        module = MODULE.replace(f' unpack: {UNPACK}', f' block-open: {UNPACK}').replace('unpack: Raw', 'block-open: Raw').replace(
            'unpack input', 'block-open input')
        found = self.found(module=module)
        self.assertEqual([line.split()[0] for line in found], ['name', 'uncovered'])
        self.assertIn('(and 1 more)', found[0])
        self.assertIn('the symbol "cdc_unpack" is called `block_open`', found[0])

    def test_arguments(self):
        self.one('arguments', 'unpack(input: bytes, max_out: I64) takes 2 arguments, the case gives 1', cases=self.case(1, args=[{'hex': ''}]))
        self.one('arguments', 'max_out is I64, the case gives bytes', cases=self.case(1, args=[{'hex': ''}, {'hex': ''}]))
        self.one('arguments', 'input is a byte string', cases=self.case(1, args=[0, 10]))
        self.one('arguments', 'does not fit I64', cases=self.case(1, args=[{'hex': ''}, 1 << 63]))

    def test_answer(self):
        self.one('answer', 'unpack gives bytes (`output_len`, `output_sha256`) or a refusal (`error`)',
                 cases=[*GOOD, {'name': 'n', 'export': 'unpack', 'args': [{'hex': ''}, 1], 'returns': 0}])
        self.one('answer', 'is_packed gives a number', cases=[*GOOD, {'name': 'n', 'export': 'is_packed', 'args': [{'hex': ''}], 'error': 1}])

    def test_uncovered(self):
        self.one('uncovered', 'no case calls `is_packed`', cases=GOOD[:2])
        self.assertEqual(self.found(cases=GOOD[:2], uncovered={'is_packed': 'a reason'}), [])
        self.one('uncovered', 'a case calls it', uncovered={'unpack': 'a reason'})

    def test_missing_and_unused_files(self):
        self.one('unused', 'b.bin is beside it and no case names it', files=['cases/b.bin'])
        self.one('missing', 'names c.bin, which is not there', cases=[*GOOD, {**GOOD[1], 'name': 'c', 'args': [{'file': 'c.bin'}, 1]}])

    def test_notice(self):
        self.one('notice', 'codec/LICENSE.codec would not travel', files=['codec/LICENSE.codec'])
        self.one('missing', 'names THANKS, which is not there', manifest=MANIFEST.replace('"NOTICE"', '"NOTICE", "THANKS"'))

    def test_types_as_they_cross(self):
        self.assertEqual(lint.arrows('() -> Bytes -> (RawPtr U8) -> [IO, Time] { n: I64 | n < 4 }'), ['()', 'Bytes', 'RawPtr U8', 'I64'])
        sized = lint.exports(['f a b = a', 'foreign export ccall "x_f" f: Bytes -> U8 -> Bytes'])[0]
        self.assertEqual(sized.signature(), 'f(a: bytes, b: U8)')
        self.assertEqual(sized.answers(), [lint.ANSWERS[0]])

    def test_only_a_fault_fails(self):
        with tempfile.TemporaryDirectory() as d:
            module = Path(d) / 'codec.cinch'
            for symbol, code, status, said in (('cdc_f', '0 - 1', 0, 'warning: negate '), ('cinch_f', '1', 1, 'symbol ')):
                module.write_text(f'f: I64 -> I64\nf x = {code}\nforeign export ccall "{symbol}" f: I64 -> I64\n')
                r = subprocess.run([sys.executable, lint.__file__, str(module)], capture_output=True, text=True, check=False)
                self.assertEqual(r.returncode, status, r)
                self.assertTrue(r.stdout.startswith(said), r)
                self.assertEqual(len(lint.faults(module)), status)
                self.assertEqual(len(lint.warnings(module)), 1 - status)
            module.write_text('f: I64 -> I64\n')
            self.assertEqual(subprocess.run([sys.executable, lint.__file__, str(module)], capture_output=True, check=False).returncode, 2)


if __name__ == '__main__':
    unittest.main()
