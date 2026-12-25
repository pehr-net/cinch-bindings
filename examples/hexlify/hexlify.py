"""Calls the Cinch library from Python and compares it with Python's own `binascii.hexlify`."""
import binascii

import hexlify

assert hexlify.hexlify(b'cinch') == b'63696e6368'
every = bytes(range(256))
assert all(hexlify.hexlify(every[:n]) == binascii.hexlify(every[:n]) for n in range(257))
big = every * 4096
assert hexlify.hexlify(big) == binascii.hexlify(big)
print('python: hexlify agrees with binascii.hexlify at every length from 0 to 256 and at 1 MiB')
