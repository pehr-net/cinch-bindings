# cinch-hexcodec

Hexadecimal text to bytes and back. An example library, written in
[Cinch](https://github.com/iand675/cinch) and compiled: no Cinch is needed to use it.

```python
import cinch_hexcodec as hexcodec

hexcodec.encode(b"\x00\xff", -1)   # b'00ff'
hexcodec.decode("00FF")            # b'\x00\xff'
hexcodec.check("0")                # raises CinchError, code 1
```

`encode(input, max_out)` refuses an answer over `max_out` bytes; a negative number sets no limit. Codes: 1
the text ends inside a pair of digits, 2 a byte is not a hexadecimal digit, 3 past `max_out`.
