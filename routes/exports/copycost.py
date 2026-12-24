"""The cost of 0062's copy: `size` (a Bytes parameter, copied in) against `lent_size` (the
same bytes lent as a pointer), each on one input of SIZE bytes, ROUNDS rounds of CALLS calls,
the median per call. Run with the routes' wheel installed: python3 copycost.py [SIZE]."""
import statistics, sys, time
import route_exports as rx

size = int(sys.argv[1]) if len(sys.argv) > 1 else 1 << 20
data = bytes(range(256)) * (size // 256) + bytes(size % 256)
CALLS, ROUNDS = 200, 15


def per_call(f):
    times = []
    for _ in range(ROUNDS):
        t = time.perf_counter_ns()
        for _ in range(CALLS):
            f(data)
        times.append((time.perf_counter_ns() - t) / CALLS)
    return statistics.median(times)


assert rx.size(data) == rx.lent_size(data) == size
copied, lent = per_call(rx.size), per_call(rx.lent_size)
print(f"copycost size={size} copied_ns={copied:.0f} lent_ns={lent:.0f} "
      f"copy_ns={copied - lent:.0f} copy_gb_s={size / max(copied - lent, 1):.2f}")
