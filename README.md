# Flang Slop
This repository is my attempt at using AI to guide my design work on (and potentially implementation of, although still very tentative on that)
flang from scratch. The idea is that I build a catalogue of questions with answers to build out my language design before
I implemented anything.
## DiamondFire MVP compiler

`flang` compiles a root file to DiamondFire code templates. The root file's compile-time `build` entry registers event handlers. Each handler's event parameter type, such as `df.Join`, selects its DiamondFire event:

```flang
comp df = @import("df");

fn on_join(e: df.Join) {
    let p = e.player();
    p.send("<green>Welcome, {p.name()}!");
}

comp build = comp fn(ctx: BuildContext) {
    match ctx {
        .DiamondFire(plot) => plot.handle(on_join),
        _ => {}
    }
}
```

```bash
cargo run -p flang -- build examples/coin_rush.fl --print   # writes examples/coin_rush.df.json
cargo run -p flang -- build examples/coin_rush.fl --send    # also gives the templates through CodeClient
cargo run -p flang -- build examples/coin_rush.fl --place   # places them on your plot with the flang-link mod (mod/)
```

The standard library is written in flang: [`crates/flang/std/df_core.fl`](crates/flang/std/df_core.fl) plus event types generated from the action dump by `scripts/gen_df_events.py` (`scripts/gen_df_std.sh` assembles `std/df.fl`). Everything in it is provisional; see `design/001_Design.md` and questions 077–081.

### Traits and operators

A type gets operators by implementing the standard library's operator traits (questions 084, 088–090). Their names and the syntax below are provisional:

```flang
comp V2 = struct {
    x: DfNum,
    y: DfNum,
    impl df.Add { fn add(self: Self, o: Self) -> Self { V2 { x = self.x + o.x, y = self.y + o.y } } }
    // The right operand's type is a trait argument: `v * 2`.
    impl df.Mul(DfNum) { inline fn mul(self: Self, k: DfNum) -> Self { V2 { x = self.x * k, y = self.y * k } } }
    // `==` and `!=` (`ne` has a default); `<`, `<=`, `>`, `>=` come from `df.PartialOrd.partial_cmp`.
    impl df.PartialEq { inline fn eq(self: Self, o: Self) -> bool { self.x == o.x && self.y == o.y } }
};
// For a type defined elsewhere, or a left operand of another type (`2 * v`):
impl df.Mul(V2, V2) for DfNum { inline fn mul(self: DfNum, v: V2) -> V2 { v * self } }
```

Traits are declared as values: `comp Scale = trait(Rhs: type = Self) { fn scale(self: Self, by: Rhs) -> Self; };`. A member written with a body is a default that an `impl` may replace. Every member without a default needs a witness in the `impl` block. Trait members can be called as methods (`v.add(w)`) when the name is unambiguous; otherwise name the trait: `v.(df.Mul(DfNum)).mul(2)`. `a += b` is `a = a + b`. `df.Big`, `df.F64` and `df.F32` implement the arithmetic and comparison traits; `df.Big` also takes a `DfNum` on either side (`coins * 2`, `2 * coins`, `coins >= 1000`).

## Repository layout

- `crates/flang` — compiler library and `flang` CLI.
- `crates/flang-lsp` — language server (`flang-lsp`), built on the compiler's analysis.
- `editors/intellij` — IntelliJ Platform plugin (RustRover, IntelliJ IDEA, and other 2025.2+ IDEs).
- `mod/` — `flang-link`, a Fabric mod that places templates on your plot (`flang build --place`).
- `plot-tests/` — programs that verify the compiler's output on a real plot.
- `design/` — language design questions and decisions.
- `examples/` — example programs.

## Editor support

The language server re-runs the compiler's staged analysis on the file whose `build` reaches the edited file. It reports:
- diagnostics, including errors in functions, `inline fn`s and struct methods that `build` does not reach, and errors inside the standard library shown at your call site. After an error, analysis continues with the next statement, so one pass reports every independent error in a function. Diagnostics are recomputed 250 ms after you stop typing;
- quick fixes for "did you mean" suggestions (names, members, `@dfir` actions), discarding an unused value with `_ =`, and wrapping a plain number in `@num(...)` where a `DfNum` is expected;
- a block count above each event handler and function ("event Join · 6 blocks"), with a warning past 150 blocks. Clicking it opens the DiamondFire code that line compiles to;
- parameter hints while typing a call, and inferred types after `let` names;
- completion and hover docs inside `@dfir`: block names, actions, game values, targets, tags and tag options, from the bundled action dump;
- hover with the types and compile-time values the compiler computed, plus `//` doc comments;
- go to definition, including into the standard library;
- find usages;
- completion for members, names in scope, and `@` built-ins. Inside a function with `comp` parameters that nothing calls yet, completion falls back to the names in scope, members of file-level names (`df.`), and members of locals with a written type (`p.` for `p: df.Player`);
- the file structure.

```bash
cargo build -p flang -p flang-lsp           # the plugin finds target/debug/* in the open project
cd editors/intellij && ./gradlew buildPlugin  # build/distributions/flang-intellij-0.1.0.zip
```

Install the zip with *Settings → Plugins → ⚙ → Install Plugin from Disk*. The plugin adds:
- syntax highlighting, including inside `{...}` interpolations;
- brace matching and commenting;
- the language server features above, through the platform's built-in LSP client;
- *Tools → flang: Build / Build and Send to DiamondFire*.

When the executables are not in the project's `target/` directory, on `PATH`, or in `~/.cargo/bin`, set their paths under *Settings → Languages & Frameworks → flang*. `./gradlew runIde` starts a sandbox IDE with the plugin installed.
