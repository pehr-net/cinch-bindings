#!/usr/bin/env python3
"""The Python loader's rules for the memory it lends and reads, tested over the C library in
place of a Cinch one: python3 project/python/test_cinch_library.py."""

import ctypes
import importlib.util
import json
import pathlib
import shutil
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent


def bytes_export(name, symbol, parameter):
    return {'name': name, 'cinch': name, 'symbol': symbol, 'type': 'RawPtr U8 -> I64 -> I64', 'status': False,
            'params': [{'cinch': 'RawPtr U8', 'c': 'ptr'}, {'cinch': 'I64', 'c': 'i64'}],
            'args': [{'name': parameter, 'kind': 'bytes', 'params': [0, 1]}],
            'result': {'cinch': 'I64', 'c': 'i64'}}


def load(where):
    """The loader as a wheel holds it: beside its manifest and a library, here one that names libc."""
    shutil.copy(HERE / 'cinch_library.py', where / '__init__.py')
    libc = next(line.split()[-1] for line in pathlib.Path('/proc/self/maps').read_text().splitlines()
                if '/libc.so' in line)
    (where / 'lib.so').symlink_to(libc)
    (where / 'exports.json').write_text(json.dumps({'shared': 'lib.so', 'exports': [
        bytes_export('length', 'strnlen', 'data'), bytes_export('path_length', 'strnlen', 'path'),
        bytes_export('text_length', 'strnlen', 'some_text'),
        bytes_export('name_length', 'strnlen', 'type_name')]}))
    spec = importlib.util.spec_from_file_location('loaded', where / '__init__.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class Lying(bytes):
    def __len__(self):
        return 1000


class Loader(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dir = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.dir.cleanup)
        cls.lib = load(pathlib.Path(cls.dir.name))

    def test_bytes_like(self):
        for given in (b'abc', bytearray(b'abc'), memoryview(b'abc'), memoryview(b'a-b-c-')[::2]):
            self.assertEqual(self.lib.length(given), 3)

    def test_a_name_is_not_contents(self):
        for given in ('data.gz', pathlib.Path('data.gz'), 5, None):
            with self.assertRaises(TypeError):
                self.lib.length(given)

    def test_a_path_parameter_takes_a_name(self):
        for given in ('data.gz', pathlib.Path('data.gz'), b'data.gz'):
            self.assertEqual(self.lib.path_length(given), 7)

    def test_a_text_parameter_takes_a_str(self):
        self.assertEqual(self.lib.text_length('h\u00e9'), 3)
        self.assertEqual(self.lib.name_length('a.B'), 3)
        with self.assertRaises(UnicodeEncodeError):
            self.lib.text_length('\udcff')
        with self.assertRaises(TypeError):
            self.lib.text_length(pathlib.Path('a'))

    def test_a_subclass_does_not_choose_its_length(self):
        lent = self.lib._as_bytes('f', 'data', Lying(b'abc'))
        self.assertIs(type(lent), bytes)
        self.assertEqual(len(lent), 3)

    def reader(self, length, data):
        i64 = ctypes.CFUNCTYPE(ctypes.c_int64, ctypes.c_int64)
        dropped = []

        class Library:
            pass
        library = Library()
        library.len, library.data = i64(lambda h: length), i64(lambda h: data)
        library.drop = ctypes.CFUNCTYPE(None, ctypes.c_int64)(dropped.append)
        read = self.lib._bytes_reader(library, {'bytes_len': 'len', 'bytes_data': 'data', 'drop': 'drop'})
        return read, dropped

    def test_a_result_is_copied_and_released_once(self):
        kept = ctypes.create_string_buffer(b'a\0b', 3)
        read, dropped = self.reader(3, ctypes.addressof(kept))
        self.assertEqual(read(9), b'a\0b')
        self.assertEqual(dropped, [9])
        self.assertEqual(self.reader(0, 0)[0](9), b'')


if __name__ == '__main__':
    unittest.main()
