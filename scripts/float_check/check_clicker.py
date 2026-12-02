"""Checks plot-tests/clicker_num.fl (compiled clicker_harness.fl) against Python integers."""
import random, sys
from dfsim import Sim

sim = Sim(sys.argv[1])
N = int(sys.argv[2]) if len(sys.argv) > 2 else 500
rng = random.Random(5)


def limbs(v):
    out = [v % 1000 * 1000]
    v //= 1000
    while v:
        out.append(v % 1000 * 1000)
        v //= 1000
    return out


def value(l):
    return sum((x // 1000) * 1000 ** i for i, x in enumerate(l))


def rnd():
    k = rng.random()
    if k < 0.1:
        return rng.choice([0, 1, 999, 1000, 999999, 10 ** 30, 10 ** 30 - 1])
    return rng.randint(0, 10 ** rng.randint(1, 45))


bad = 0
steps = {}


def run(name, fn, args):
    s0 = sim.steps
    r = sim.call(fn, args)
    steps.setdefault(name, []).append(sim.steps - s0)
    return r


def expect(name, got, want, info):
    global bad
    if got != want:
        bad += 1
        if bad < 10:
            print('FAIL', name, info, got, want)


for _ in range(N):
    a, b = rnd(), rnd()
    expect('add', run('add', 'hc_add', [limbs(a), limbs(b)]), limbs(a + b), (a, b))
    expect('sub', run('sub', 'hc_sub', [limbs(a), limbs(b)]), limbs(max(a - b, 0)), (a, b))
    expect('mul', run('mul', 'hc_mul', [limbs(a), limbs(b)]), limbs(a * b), (a, b))
    d = rng.randint(1, 10 ** 9 - 1)
    expect('div', run('div', 'hc_div', [limbs(a), d * 1000]), limbs(a // d), (a, d))
    expect('cmp', run('cmp', 'hc_cmp', [limbs(a), limbs(b)]), ((a > b) - (a < b)) * 1000, (a, b))
    x = rng.randint(0, 10 ** 12)
    expect('from', run('from', 'hc_from', [x * 1000]), limbs(x), x)
    if a < 10 ** 15:
        expect('to_num', run('to_num', 'hc_to_num', [limbs(a)]), a * 1000, a)
for _ in range(60):
    a, k = rng.randint(0, 3000), rng.randint(0, 30)
    expect('pow', run('pow', 'hc_pow', [limbs(a), k * 1000]), limbs(a ** k), (a, k))
expect('sci', sim.call('hc_sci', [15000, 29000]), limbs(15 * 10 ** 29), '1.5e30')
for v in [0, 7, 123456789012, 10 ** 12, 1234567 * 10 ** 50, 999999999 * 10 ** 20]:
    print(f'display {v:.4g}'.ljust(22), sim.call('hc_display', [limbs(v)]))
for name, s in steps.items():
    print(f'{name:7} {len(s):5} cases   blocks run: avg {sum(s) / len(s):7.1f}  max {max(s)}')
print('mismatches:', bad)
