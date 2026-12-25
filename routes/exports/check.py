#!/usr/bin/env python3
"""The Python half of the export routes' type test: calls each export of route-exports.cinch
through its wheel (`import route_exports`) and prints the lines check.rs prints, `name value`,
then the Python-only cases (keywords, refused arguments) on lines starting `py `.

Exit status: 0 done; 1 an answer is not the one expected.
"""

import math
import pathlib
import sys

import route_exports as rx

wrong = False


def put(name, got, want):
    global wrong
    print(f'{name} {got}')
    if got != want:
        print(f'check.py: {name} gave {got}, not {want}', file=sys.stderr)
        wrong = True


def refused(name, call, error):
    """`call()` raises `error`: its message is printed, so a reader sees what a user sees."""
    try:
        got = call()
    except error as e:
        put(f'py {name}', f'{type(e).__name__}', error.__name__)
        print(f'#   {e}')
        return
    put(f'py {name}', f'returned {got}', error.__name__)


def fmt(x):
    """A float as Rust's Display writes it: no `.0` on a whole number, `inf` for infinity."""
    if math.isinf(x):
        return 'inf' if x > 0 else '-inf'
    return str(int(x)) if x == int(x) else repr(x)


put('next_i8(127)', str(rx.next_i8(127)), '-128')
put('next_i8(-1)', str(rx.next_i8(-1)), '0')
put('next_i16(32767)', str(rx.next_i16(32767)), '-32768')
put('next_i32(2147483647)', str(rx.next_i32(2**31 - 1)), '-2147483648')
put('next_i64(9223372036854775807)', str(rx.next_i64(2**63 - 1)), '-9223372036854775808')
put('next_u8(255)', str(rx.next_u8(255)), '0')
put('next_u16(65535)', str(rx.next_u16(2**16 - 1)), '0')
put('next_u32(4294967295)', str(rx.next_u32(2**32 - 1)), '0')
put('next_u64(18446744073709551615)', str(rx.next_u64(2**64 - 1)), '0')
put('next_isize(-2)', str(rx.next_isize(-2)), '-1')
put('next_usize(41)', str(rx.next_usize(41)), '42')
put('half_f64(3.0)', fmt(rx.half_f64(3.0)), '1.5')
put('half_f32(0.5)', fmt(rx.half_f32(0.5)), '0.25')
put('half_f64(inf)', fmt(rx.half_f64(math.inf)), 'inf')
put('mix(1, 2.5, 4)', fmt(rx.mix(1, 2.5, 4)), '11')
put('answer()', str(rx.answer()), '42')
put('nothing(7)', '()' if rx.nothing(7) is None else 'not None', '()')
put('byte_sum("abc")', str(rx.byte_sum(b'abc')), '294')
put('byte_sum(b"\\xff\\x00")', str(rx.byte_sum(b'\xff\x00')), '255')
put('byte_sum("")', str(rx.byte_sum(b'')), '0')
put('chars("h\u00e9llo")', str(rx.chars('h\u00e9llo'.encode())), '5')
put('chars(b"\\xff")', str(rx.chars(b'\xff')), '-1')

put('reversed("abc")', str(list(rx.reversed(b'abc'))), '[99, 98, 97]')
put('reversed("")', str(list(rx.reversed(b''))), '[]')
put('reversed(100000 bytes)', str(sum(len(rx.reversed(bytes(range(256)) * 400)) for _ in range(50))), '5120000')
put('echo("abc")', str(list(rx.echo(b'abc'))), '[97, 98, 99]')
put('echo("")', str(list(rx.echo(b''))), '[]')
put('echo(1 MiB) x20', str(sum(len(rx.echo(bytes(1 << 20))) for _ in range(20))), '20971520')
put('pick(true, "ab", "cde")', str(list(rx.pick(True, b'ab', b'cde'))), '[97, 98]')
put('pick(false, "ab", "cde")', str(list(rx.pick(False, b'ab', b'cde'))), '[99, 100, 101]')
put('both(true, true)', str(rx.both(True, True)).lower(), 'true')
put('both(true, false)', str(rx.both(True, False)).lower(), 'false')
put('flip(false)', str(rx.flip(False)).lower(), 'true')

# Python only: keywords by the Cinch parameter names, a path, a bytearray, a float where an
# integer is declared, and arguments refused before the call.
put('py mix(a=1, b=2.5, c=4)', fmt(rx.mix(a=1, b=2.5, c=4)), '11')
put('py mix(1, c=4, b=2.5)', fmt(rx.mix(1, c=4, b=2.5)), '11')
refused('byte_sum(Path("ab"))', lambda: rx.byte_sum(pathlib.Path('ab')), TypeError)
refused('byte_sum("ab")', lambda: rx.byte_sum('ab'), TypeError)
put('py byte_sum(bytearray(b"ab"))', str(rx.byte_sum(bytearray(b'ab'))), '195')
put('py next_i64(True)', str(rx.next_i64(True)), '2')
refused('next_i8(128)', lambda: rx.next_i8(128), OverflowError)
refused('next_u8(-1)', lambda: rx.next_u8(-1), OverflowError)
refused('next_u64(2**64)', lambda: rx.next_u64(2**64), OverflowError)
refused('next_i64(1.5)', lambda: rx.next_i64(1.5), TypeError)
refused('mix(1, 2.5)', lambda: rx.mix(1, 2.5), TypeError)
refused('mix(1, 2.5, 4, d=0)', lambda: rx.mix(1, 2.5, 4, d=0), TypeError)
put('py help(mix)', rx.mix.__doc__, 'Cinch `mix: I32 -> F64 -> U8 -> F64`, C symbol `rt_mix`.')
put('py reversed type', type(rx.reversed(b'ab')).__name__, 'bytes')
put('py both type', type(rx.both(True, True)).__name__, 'bool')
refused('flip(1)', lambda: rx.flip(1), TypeError)
sys.exit(1 if wrong else 0)
