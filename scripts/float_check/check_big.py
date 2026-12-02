"""Checks df.Big (compiled big_harness.fl): results against a reference build
of the harness (same digits expected), and comparisons against exact values."""
import random, sys
from fractions import Fraction as F
from dfsim import Sim

new = Sim(sys.argv[1])
old = Sim(sys.argv[2]) if len(sys.argv) > 2 else None
N = int(sys.argv[3]) if len(sys.argv) > 3 else 2000
rng = random.Random(9)
ZERO_E = -1000000000


def big():
    """(m, e) as raw DF values, normalized like df.Big."""
    if rng.random() < 0.05:
        return (0, ZERO_E * 1000)
    m = rng.randint(100000, 999999) * rng.choice([1, -1])
    e = rng.choice([rng.randint(-20, 40), rng.randint(0, 8), 5])
    return (m * 1000, e * 1000)


def exact(b):
    m, e = b[0] // 1000, b[1] // 1000
    return F(0) if m == 0 else m * F(10) ** (e - 5)


bad, steps_new, steps_old = 0, {}, {}


def run(sim, steps, op, args):
    s0 = sim.steps
    r = sim.call('hb_' + op, list(args))
    steps.setdefault(op, []).append(sim.steps - s0)
    return r


for i in range(N):
    a, b = big(), big()
    if i % 4 == 0:  # close values, to exercise cancellation and equal exponents
        b = (a[0] + rng.randint(-5, 5) * 1000 if a[0] else a[0], a[1])
        if abs(b[0]) < 100000000 and b[0]:
            b = a
    args = [a[0], a[1], b[0], b[1]]
    for op in ['add', 'sub', 'mul', 'div']:
        if op == 'div' and b[0] == 0:
            continue
        r = run(new, steps_new, op, args)
        if old:
            want = run(old, steps_old, op, args)
            if r != want:
                bad += 1
                if bad < 12:
                    print('DIFF', op, a, b, 'new', r, 'old', want)
    x, y = exact(a), exact(b)
    for op, ok in [('lt', x < y), ('le', x <= y), ('gt', x > y), ('ge', x >= y)]:
        r = run(new, steps_new, op, args)
        if old:
            run(old, steps_old, op, args)
        if r != (1000 if ok else 0):
            bad += 1
            if bad < 12:
                print('CMP', op, a, b, r)
for op, s in steps_new.items():
    o = steps_old.get(op)
    print(f'{op:4} blocks run: avg {sum(s) / len(s):6.1f}' + (f'   (before: {sum(o) / len(o):6.1f})' if o else ''))
print('mismatches:', bad)
