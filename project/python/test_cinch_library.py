#!/usr/bin/env python3
"""The Python loader's rules for the memory it lends and reads, tested over the C library in
place of a Cinch one: python3 project/python/test_cinch_library.py."""

import array
import ctypes
import importlib.util
import json
import mmap
import pathlib
import shutil
import sys
import tempfile
import threading
import unittest

HERE = pathlib.Path(__file__).resolve().parent


def bytes_export(name, symbol, parameter):
    return {'name': name, 'cinch': name, 'symbol': symbol, 'type': 'RawPtr U8 -> I64 -> I64', 'status': False,
            'params': [{'cinch': 'RawPtr U8', 'c': 'ptr'}, {'cinch': 'I64', 'c': 'i64'}],
            'args': [{'name': parameter, 'kind': 'bytes', 'params': [0, 1]}],
            'result': {'cinch': 'I64', 'c': 'i64'}}


# memmem over two arguments: 0 when the second is not in the first.
TWO = {**bytes_export('two', 'memmem', 'data'), 'params': bytes_export('', '', '')['params'] * 2,
       'args': [{'name': 'data', 'kind': 'bytes', 'params': [0, 1]}, {'name': 'part', 'kind': 'bytes', 'params': [2, 3]}]}


def load(where):
    """The loader as a wheel holds it: beside its manifest and a library, here one that names libc."""
    shutil.copy(HERE / 'cinch_library.py', where / '__init__.py')
    libc = next(line.split()[-1] for line in pathlib.Path('/proc/self/maps').read_text().splitlines()
                if '/libc.so' in line)
    (where / 'lib.so').symlink_to(libc)
    (where / 'exports.json').write_text(json.dumps({'shared': 'lib.so', 'exports': [
        bytes_export('length', 'strnlen', 'data'), bytes_export('path_length', 'strnlen', 'path'),
        bytes_export('text_length', 'strnlen', 'some_text'),
        bytes_export('name_length', 'strnlen', 'type_name'), TWO,
        {**bytes_export('refuses', 'strnlen', 'data'), 'status': True}]}))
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
        cls.lib._COPY_UNDER = 0   # short inputs take the long ones' way too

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

    def lend(self, value):
        """What the loader would pass: the bytes at the address and length it gives, whether they are
        `value`'s own, and what it holds."""
        held = []
        where, n = self.lib._lend('f', 'data', value, held)
        if isinstance(where, bytes):
            return where[:n], where is value, held
        return ctypes.string_at(where, n) if n else b'', True, held

    def test_a_subclass_does_not_choose_its_length(self):
        self.assertEqual(self.lend(Lying(b'abc'))[0], b'abc')
        self.assertEqual(self.lib.length(Lying(b'abc')), 3)

    def mapped(self):
        with tempfile.TemporaryFile() as f:
            f.write(b'mapped')
            f.flush()
            return mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)

    def test_a_read_only_run_of_bytes_is_lent_as_it_is(self):
        for given in (b'abc', memoryview(b'abc'), memoryview(b'xabcx')[1:4], Lying(b'abc'), self.mapped(),
                      memoryview(b'0123456789ab').cast('i'), b'', memoryview(b'')):
            contents, own, held = self.lend(given)
            self.assertEqual((contents, own), (memoryview(given).tobytes(), True))
            self.lib._give_back(held)

    def test_what_can_be_rewritten_is_copied(self):
        for given in (bytearray(b'abc'), memoryview(bytearray(b'abc')), memoryview(bytearray(b'abc')).toreadonly(),
                      memoryview(bytearray(b'abc')).toreadonly()[:], array.array('H', [1, 2])):
            self.assertEqual(self.lend(given)[:2], (memoryview(given).tobytes(), False))

    def test_bytes_in_steps_are_copied_in_order(self):
        for given in (memoryview(b'a-b-c-')[::2], memoryview(b'cba')[::-1]):
            self.assertEqual(self.lend(given)[:2], (b'abc', False))

    def test_a_rewritten_bytearray_is_read_as_one_content(self):
        contents = [b'a' * (4 << 20), b'b' * (4 << 20)]
        kept, stop = bytearray(contents[0]), threading.Event()
        rewritten = 0

        def rewrite():
            nonlocal rewritten
            while not stop.is_set():
                rewritten += 1
                kept[:] = contents[rewritten % 2]
        thread = threading.Thread(target=rewrite)
        thread.start()
        try:   # where one content gives way to the other, "ab" or "ba" stands
            mixed = sum(self.lib.two(kept, part) != 0 for _ in range(100) for part in (b'ab', b'ba'))
        finally:
            stop.set()
            thread.join()
        self.assertGreater(rewritten, 10)
        self.assertEqual(mixed, 0)

    def test_a_lent_buffer_is_held_for_the_call_only(self):
        mapped = self.mapped()
        held = self.lend(mapped)[2]
        with self.assertRaises(BufferError):
            mapped.close()
        self.lib._give_back(held)
        before = sys.getrefcount(mapped)
        for _ in range(100):
            self.assertEqual(self.lib.length(mapped), 6)
        self.assertEqual(sys.getrefcount(mapped), before)
        mapped.close()

    def test_a_refused_call_gives_its_buffers_back(self):
        mapped, kept = self.mapped(), bytearray(b'abc')
        for given in (mapped, kept):
            with self.assertRaises(TypeError):
                self.lib.two(given, 5)
        with self.assertRaises(self.lib.CinchError):
            self.lib.refuses(mapped)
        with self.assertRaises(self.lib.CinchError):
            self.lib.refuses(kept)
        mapped.close()
        kept.append(0)

    def test_a_short_buffer_is_copied(self):
        self.lib._COPY_UNDER = 4
        try:
            self.assertEqual(self.lend(memoryview(b'abc'))[:2], (b'abc', False))
            contents, own, held = self.lend(memoryview(b'abcd'))
            self.assertEqual((contents, own), (b'abcd', True))
            self.lib._give_back(held)
        finally:
            self.lib._COPY_UNDER = 0

    def test_without_the_buffer_calls_it_copies(self):
        calls, self.lib._BUFFER = self.lib._BUFFER, None
        try:
            self.assertEqual(self.lend(memoryview(b'abc'))[:2], (b'abc', False))
            self.assertEqual(self.lib.length(memoryview(b'abc')), 3)
        finally:
            self.lib._BUFFER = calls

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
