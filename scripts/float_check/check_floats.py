"""Checks the compiled F64/F32 library against IEEE 754 results, bit for bit."""
import math, random, struct, sys
from fractions import Fraction as F
from dfsim import Sim, wrap, jdiv

sim = Sim(sys.argv[1])
N = int(sys.argv[2]) if len(sys.argv) > 2 else 3000
rng = random.Random(int(sys.argv[3]) if len(sys.argv) > 3 else 1)


def d2b(x):
    return struct.unpack('<q', struct.pack('<d', x))[0]


def b2d(b):
    return struct.unpack('<d', struct.pack('<q', b))[0]


def is_nan64(b):
    return (b & ((1 << 63) - 1)) > 0x7FF0000000000000


# -- f32 reference: exact rounding of a Fraction to binary32 (ties to even) --
def round_f32(q):
    """Bits (unsigned 32) of the binary32 nearest to the rational q (or inf)."""
    if q == 0:
        return 0
    sign = 1 if q < 0 else 0
    q = abs(q)
    e = math.floor(math.log2(q.numerator) - math.log2(q.denominator))
    while F(2) ** e > q:
        e -= 1
    while F(2) ** (e + 1) <= q:
        e += 1
    e = max(e, -126)
    scaled = q / F(2) ** (e - 23)  # significand units
    n = scaled.numerator // scaled.denominator
    rem = scaled - n
    if rem > F(1, 2) or (rem == F(1, 2) and n % 2 == 1):
        n += 1
    if n == 1 << 24:
        n >>= 1
        e += 1
    if e > 127:
        return (sign << 31) | 0x7F800000
    if n < (1 << 23):  # subnormal
        return (sign << 31) | n
    return (sign << 31) | ((e + 127) << 23) | (n - (1 << 23))


def f32_val(b):
    s = -1 if b >> 31 else 1
    e = (b >> 23) & 0xFF
    f = b & 0x7FFFFF
    if e == 0xFF:
        return None if f else s * math.inf
    if e == 0:
        return s * F(f) * F(2) ** -149
    return s * F(f | 0x800000) * F(2) ** (e - 150)


def f32_float(b):
    v = f32_val(b)
    if v is None:
        return math.nan
    if isinstance(v, float):
        return v
    return -0.0 if (v == 0 and b >> 31) else float(v)


def ref32(op, a, b):
    # f32 inputs are exact doubles, and rounding the double result once more is
    # correctly rounded for + - * / (53 >= 2 * 24 + 2).
    r = ref64(op, d2b(f32_float(a)), d2b(f32_float(b)))
    if r == 'nan':
        return 'nan'
    r = b2d(r)
    sign = 0x80000000 if math.copysign(1.0, r) < 0 else 0
    if math.isinf(r):
        return sign | 0x7F800000
    if r == 0:
        return sign
    return sign | round_f32(F(abs(r)))


# -- inputs --
def rand64():
    k = rng.random()
    if k < 0.05:
        return rng.choice([0, 1 << 63, 0x7FF0000000000000, 0xFFF0000000000000, 0x7FF8000000000000,
                           1, 0x000FFFFFFFFFFFFF, 0x0010000000000000, 0x7FEFFFFFFFFFFFFF, d2b(1.0), d2b(-1.0)])
    if k < 0.15:  # subnormal
        return rng.getrandbits(52) | (rng.getrandbits(1) << 63)
    if k < 0.25:  # extremes
        e = rng.choice([1, 2, 3, 2045, 2046, 1000, 1023, 1024, 50, 1990])
        return (rng.getrandbits(1) << 63) | (e << 52) | rng.getrandbits(52)
    if k < 0.40:  # short significands, exercising ties
        e = rng.randint(1000, 1050)
        return (rng.getrandbits(1) << 63) | (e << 52) | (rng.getrandbits(8) << 44)
    return (rng.getrandbits(1) << 63) | (rng.randint(1, 2046) << 52) | rng.getrandbits(52)


def near(b):
    """Something close to b, to exercise cancellation."""
    return b ^ rng.choice([1, 3, 1 << 63, 0, 1 << rng.randint(0, 51)])


def rand32():
    k = rng.random()
    if k < 0.05:
        return rng.choice([0, 0x80000000, 0x7F800000, 0xFF800000, 0x7FC00000, 1, 0x7FFFFF, 0x800000, 0x7F7FFFFF, 0x3F800000])
    if k < 0.15:
        return rng.getrandbits(23) | (rng.getrandbits(1) << 31)
    if k < 0.25:
        e = rng.choice([1, 2, 253, 254, 100, 127, 128])
        return (rng.getrandbits(1) << 31) | (e << 23) | rng.getrandbits(23)
    if k < 0.40:
        return (rng.getrandbits(1) << 31) | (rng.randint(120, 135) << 23) | (rng.getrandbits(6) << 17)
    return (rng.getrandbits(1) << 31) | (rng.randint(1, 254) << 23) | rng.getrandbits(23)


def ref64(op, a, b):
    x, y = b2d(a), b2d(b)
    try:
        r = {'add': lambda: x + y, 'sub': lambda: x - y, 'mul': lambda: x * y, 'div': lambda: x / y}[op]()
    except ZeroDivisionError:
        if x == 0 or math.isnan(x):
            return 'nan'
        r = math.copysign(math.inf, x) * math.copysign(1.0, y)
    except OverflowError:
        r = math.copysign(math.inf, x * y if op != 'div' else x / 1 * math.copysign(1, y))
    if math.isnan(r):
        return 'nan'
    return d2b(r)


fails = {}
steps = {}


def check(name, got, want, info):
    if want == 'nan':
        ok = got is not None and (is_nan64(got) if name.startswith('64') else (got & 0x7FFFFFFF) > 0x7F800000)
    else:
        ok = got == want
    if not ok:
        fails.setdefault(name, []).append((info, got, want))


def run(name, fn, args):
    s0 = sim.steps
    r = sim.call(fn, list(args))
    steps.setdefault(name, []).append(sim.steps - s0)
    return r


for i in range(N):
    a = rand64()
    b = near(a) if i % 5 == 0 else rand64()
    sa, sb = wrap(a), wrap(b)
    for op in ['add', 'sub', 'mul', 'div']:
        check('64 ' + op, run('64 ' + op, 'h64_' + op, [sa, sb]), ref64(op, sa, sb), (hex(a), hex(b)))
    x, y = b2d(sa), b2d(sb)
    for op, fn in [('lt', lambda: x < y), ('le', lambda: x <= y), ('eq', lambda: x == y), ('ge', lambda: x >= y)]:
        check('64 ' + op, run('64 ' + op, 'h64_' + op, [sa, sb]), 1000 if fn() else 0, (hex(a), hex(b)))

    a32 = rand32()
    b32 = (a32 ^ rng.choice([1, 3, 1 << 31, 0])) if i % 5 == 0 else rand32()
    for op in ['add', 'sub', 'mul', 'div']:
        check('32 ' + op, run('32 ' + op, 'h32_' + op, [a32, b32]), ref32(op, a32, b32), (hex(a32), hex(b32)))
    xa, xb = f32_val(a32), f32_val(b32)
    if xa is not None and xb is not None:
        check('32 lt', run('32 lt', 'h32_lt', [a32, b32]), 1000 if xa < xb else 0, (hex(a32), hex(b32)))
        check('32 ge', run('32 ge', 'h32_ge', [a32, b32]), 1000 if xa >= xb else 0, (hex(a32), hex(b32)))
    if xa is not None:
        w = d2b(float(xa)) if not isinstance(xa, float) else d2b(xa)
        if xa == 0 and a32 >> 31:
            w = d2b(-0.0)
        check('32 to_f64', run('32 to_f64', 'h32_to_f64', [a32]), w, hex(a32))

    # DfNum conversions: raw thousandths
    raw = rng.choice([rng.randint(-10**6, 10**6), rng.randint(-10**18, 10**18) // 7, rng.randint(-2**63, 2**63 - 1),
                      rng.randint(-10**9, 10**9) * 1000, rng.randint(-10**15, 10**15) * 1000])
    check('64 from', run('64 from', 'h64_from', [raw]), d2b(float(F(raw, 1000))), raw)
    check('32 from', run('32 from', 'h32_from', [raw]), round_f32(F(raw, 1000)) if raw else 0, raw)
    v = b2d(sa)
    if not math.isnan(v):
        t = v * 1000.0
        want = 0 if math.isnan(t) else (2**63 - 1 if t >= 2**63 else (-2**63 if t <= -2**63 else int(t)))
        check('64 to_num', run('64 to_num', 'h64_to_num', [sa]), want, hex(a))

for name in sorted(steps):
    s = steps[name]
    f = fails.get(name, [])
    print(f'{name:12} {len(s):6} cases  {len(f):5} wrong   blocks run: avg {sum(s)/len(s):6.1f}  max {max(s)}')
for name, f in fails.items():
    for info, got, want in f[:4]:
        print('  FAIL', name, info, 'got', got if got is None else hex(got & ((1 << 64) - 1)), 'want', want if want == 'nan' else hex(want & ((1 << 64) - 1)))

for b in [d2b(1.0), d2b(-0.5), d2b(1234.5678), d2b(1e57), d2b(-1.23456e-20), d2b(math.inf), 0x7FF8000000000000, d2b(5e-324), d2b(1.7976931348623157e308), d2b(2.5e12)]:
    print(f'display {b2d(b)!r:>25} -> {sim.call("h64_display", [b])}')
