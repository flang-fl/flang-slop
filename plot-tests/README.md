# Plot tests

Programs that verify the compiler's DiamondFire output on a real plot: the
things the action dump and Hypercube's source cannot settle on their own.


## Benchmark: `bench.fl`

Compares `df.Big`, `df.F64`, `df.F32` and "+1 clicker nums" (`clicker_num.fl`: whole numbers as a list of 3-digit pieces) with `DfNum` for add, multiply, divide, compare and `pow(x, 50)`.

```bash
cargo run -p flang -- build plot-tests/bench.fl --place
```

Type `@bench` in chat (`@bench small` or `@bench large` for 50 or 1000 operations per batch). Each operation is timed with `df.micros()` (DF's *Microseconds Since Startup*, with nanosecond decimals) in batches of one tick each, separated by waits. An empty loop is timed and subtracted. Each type is shown as a multiple of DfNum's time ("Big 117×"), with its own µs per operation.

## Clicker game: `clicker.fl`

A small game built on `clicker_num.fl` (coins of any size) and an upgrade table written once as compile-time data (questions 086, 101–103).

```bash
cargo run -p flang -- build plot-tests/clicker.fl --place
```

Right-click to earn coins; type `@shop` for the upgrades and `@buy <id>` (such as `@buy glove`) to buy a level. Passive income arrives every second, with the balance in the action bar. Coins and levels are saved per player. Adding a row to `UPGRADES` adds the upgrade everywhere; players who joined before get it at level 0.

`scripts/float_check/check_clicker_game.py` plays it in the simulator: joining, clicking, buying, the shop text, 70 prices against exact integers, and income.

## Incremental game: `starforge.fl`

An active incremental game: you hammer fallen stars on an anvil. Nothing is earned while you wait.

```bash
cargo run -p flang -- build plot-tests/starforge.fl --place
```

- **Playing:**
  - Right-click strikes the anvil.
  - Striking builds heat, which multiplies sparks and fades by half each second, so it settles at a level set by your click speed and heat upgrades. At 100 heat the metal turns white-hot (×5 for four seconds).
  - Balanced for 14–20 clicks per second: by a rough model, the first quench comes after 11–18 minutes and the first reforge after 2–4 hours.
  - Crits multiply a strike.
  - A falling star pays out if you sneak within three seconds.
- **The menu (press F):**
  - It has the three shops, quench and reforge (each with a confirmation screen), your records, and how to play.
  - In a shop, left-click buys one level and right-click buys as many as you can afford.
  - Each upgrade's item shows its level in the name, which is yellow if you can afford it, red if not, and green when fully upgraded. Affordable items glow.
  - The lore has a line of description, what the upgrade gives now and at the next level, and the cost (with your balance if you're short).
  - Each button carries its action in a hidden item tag, and shop items also carry their upgrade id. A click reads the clicked item's tags, so the layout can change without touching the click code.
- **Three layers:**
  - Forge upgrades are bought with sparks.
  - Quenching resets them for temper, which boosts sparks and buys temper upgrades.
  - Reforging resets those for starmetal, which buys permanent runes.
- **Saves stay compatible:**
  - Levels are stored by upgrade id, so new upgrades start at level 0 and the table order doesn't matter.
  - New saved values get a step in `migrate` and a higher `SAVE_VERSION`. The comment at the top of the file explains how.

`scripts/float_check/check_starforge.py` plays it in the simulator through the menus. It covers heat, the shops, crits, stars and both resets. Given a second build with an added upgrade and a new saved value, it also checks that the old save still works.

## `selftest.fl`

```bash
cargo run -p flang -- build plot-tests/selftest.fl --send
```

Place every template on a dev plot (the `--send` flag gives them to you through
CodeClient), then type `@test` in chat.

- **Automatic checks** run on the plot and compare against the expected
  value: arithmetic, ranges and loops, `&&`/`||`, `if` values, functions
  returning structs, early `return`, text interpolation and text conditions,
  game and per-player variables, `%var(...)` in variable names, the player
  list, and conditions on a selected player.
- **Manual checks** show or do something and wait for your answer in chat:
  - `@lgtm`: it looked right;
  - `@no <what you saw>`: it did not;
  - `@<code>`: type the code the check showed you (action bar, title, message);
  - `@skip`: skip the check.

  One check asks you to sneak instead.

Each result appears as a green ✔ or red ✘ line, followed by a summary.
Chat messages starting with `@` are cancelled, so they do not reach other
players.

To add a check, write an automatic one as a `check`/`check_num`/`check_text`
call in an `auto_*` function. For a manual one, add a branch to `show_step`
and raise `LAST`.

## Results

**2026-12-02**: 47 passed, 2 failed. Every automatic check passed, which
confirms on a real plot:
- DF's Range includes its end value (the compiler emits `end - 1`);
- `%var(...)` in variable names (per-player storage);
- conditions and game values on a selected player;
- For Each over "Plot Player UUIDs";
- the `df.item` format and the template item;
- interpolated numbers format as `3` and `1.5`.

The two failures were test problems, now fixed:
- **launch up:** `launch_up(power)` applies `power / 10` blocks per tick, so
  power 1 is invisible; the check now uses 10.
- **sneak:** DF fires the Sneak event *before* the player's sneaking state
  changes, so `is_sneaking()` is false inside it. The check now waits a tick,
  and the stdlib documents this.

### 2026-12-02 (second run): 64 passed, 3 failed

- New math, movement and boss bar checks passed: `floor`/`ceil`/`round` (half rounds up), `abs`, `min`, `max`, `clamp`, `pow`, `root`, `launch_forward`, walk speed, boss bar.
- `log(1000, 10)` is 2.999 and `log(10^12, 10)` is 11.999: DF truncates the double result to 3 decimals. `df.log10_floor` corrects for it; the self-test now checks both.
- A spawned process did not receive its argument: Start Process's *Local Variables: Copy* copies `local`-scope variables, not line variables. Processes now take parameters like functions (the Start Process chest), and copy them on entry because a variable argument arrives as a reference.

### Pending (not yet run in game)

- `df.F64` and `df.F32` bit patterns in `auto_float` (these also check DF's 64-bit Bitwise behaviour and raw number literals).
- Operators through std traits in `auto_big_ops` (`big * 3`, `3 * big`, `+=`, `big >= 1000`, `!=`, `big.(df.Ord).cmp(...)`) and NaN ordering in `auto_float`. The same expressions were checked in `scripts/float_check/dfsim.py`.
- `df.Big` checks in `auto_big`, and a per-player `df.Big` variable in `auto_storage`. Expected digits for `1.15^1000` come from a Python model of DF numbers (3 decimals, truncating multiply and divide, truncated logarithms) with the same algorithm.
- Spawned process arguments, now passed through the Start Process chest.

### Benchmark, 2026-12-02 (`@bench large`: 1000 operations × 5 batches, private node)

µs per operation, empty loop subtracted; × is the multiple of DfNum's time.

| operation | DfNum | Big | F64 | F32 | +1 clicker (≈1.5e30) |
|---|---|---|---|---|---|
| add | 0.07 | 8.64 (122×) | 9.84 (139×) | 11.06 (157×) | 3.37 (48×) |
| multiply | 0.18 | 6.96 (38×) | 11.57 (64×) | 11.40 (63×) | 16.12 (89×, by 1001) |
| divide | 0.19 | 7.12 (37×) | 23.82 (123×) | 8.87 (46×) | 14.70 (76×, by 1001) |
| compare | 0.12 | 14.43 (121×) | 2.03 (17×) | 2.24 (19×) | 2.37 (20×) |
| pow(x, 50) | 0.14 | 78.16 (562×) | 104.4 (751×) | 86.69 (623×) | 85.2 (613×, 2^50) |

Against the block counts from `scripts/float_check` this is about 0.09 to 0.13 µs per block run for the float and list code, and about 0.16 µs for `Big`.

### Benchmark after the `Big` speed-ups (same day, `@bench large`)

Direct comparison, and no digit search after add, multiply and divide (identical results, checked with `scripts/float_check/check_big.py`).

| `Big`, µs per operation | before | after | time saved | speed-up |
|---|---|---|---|---|
| add | 8.64 | 5.97 | 31 % | 1.45× |
| multiply | 6.96 | 3.25 | 53 % | 2.14× |
| divide | 7.12 | 3.45 | 52 % | 2.06× |
| compare | 14.43 | 1.55 | 89 % | 9.3× |
| pow(x, 50) | 78.16 | 42.13 | 46 % | 1.86× |

Unchanged types moved between the two runs too (F32 add +11 %, +1 clicker add +72 %), so differences under about 20 % are within run-to-run noise.
