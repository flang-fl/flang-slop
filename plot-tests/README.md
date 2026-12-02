# Plot tests

Programs that verify the compiler's DiamondFire output on a real plot: the
things the action dump and Hypercube's source cannot settle on their own.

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
