# Checking `df.F64` and `df.F32`

`dfsim.py` runs compiled DiamondFire templates in Python with Hypercube's
number semantics (a Java `long` of thousandths, wrapping arithmetic, `x` as
`a * b / 1000`, `/` as `a * 1000 / b`, 64-bit `Bitwise` on raw values). It
covers the blocks the float library uses.

`check_floats.py` compares the compiled library with IEEE 754 results bit for
bit, on random and edge-case inputs (subnormals, infinities, NaN, signed zero,
ties, cancellation), and prints the blocks run per operation.

```bash
cargo run -p flang -- build scripts/float_check/harness.fl -o /tmp/float_harness.json
cd scripts/float_check && python3 check_floats.py /tmp/float_harness.json 3000
```

Arguments: the compiled harness, cases per operation, and an optional random seed.

`check_clicker.py` does the same for the "+1 clicker nums" in
`plot-tests/clicker_num.fl` (lists of 3-digit pieces), against Python integers:

```bash
cargo run -p flang -- build plot-tests/clicker_harness.fl -o /tmp/clicker_harness.json
cd scripts/float_check && python3 check_clicker.py /tmp/clicker_harness.json 500
```

`check_clicker_game.py` plays the clicker game `plot-tests/clicker.fl` (events, chat commands, the shop text, prices and income):

```bash
cargo run -p flang -- build plot-tests/clicker.fl -o /tmp/clicker.json
cd scripts/float_check && python3 check_clicker_game.py /tmp/clicker.json
```

`check_starforge.py` plays `plot-tests/starforge.fl`. Give it a second build with an added upgrade (`chisel`) and save version 2 to check that old saves still load:

```bash
cargo run -p flang -- build plot-tests/starforge.fl -o /tmp/sf.json
cd scripts/float_check && python3 check_starforge.py /tmp/sf.json [/tmp/sf2.json]
```

`check_big.py` checks `df.Big` (`big_harness.fl`): comparisons against exact
values, and, given a second compiled harness from an earlier version of the
standard library, that every result has the same digits as before.
