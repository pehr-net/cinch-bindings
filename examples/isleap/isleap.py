"""Calls the Cinch library from Python and compares it with Python's own `calendar.isleap`."""
import calendar

import isleap

assert isleap.isleap(2024) is True
assert isleap.isleap(1900) is False
assert all(isleap.isleap(y) is calendar.isleap(y) for y in range(1, 10000))
print('python: isleap agrees with calendar.isleap for the years 1 to 9999')
