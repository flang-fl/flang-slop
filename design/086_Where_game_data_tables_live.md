# Question

Where should game data tables, such as the list of upgrades or gear with their prices, effects, and scaling, live in a flang DiamondFire program: in source code evaluated at compile time, or in runtime variables?

DiamondFire creators call a system "softcoded" when adding an upgrade means adding data, not writing new code. flang can get that property two ways, with different costs.

# Research

- [Question 017](017_Comptime_if_syntax.md) and [Question 067](067_Comptime_execution_and_caching.md) — compile-time branching and execution. A compile-time loop that generates code per table entry would be the loop counterpart of `@if`; its spelling is not decided (written `@for` below).
- [Question 085](085_DiamondFire_lists_and_dictionaries.md) — runtime lists and dictionaries.
- [Nystrom, *Game Programming Patterns*, "Type Object"](https://gameprogrammingpatterns.com/type-object.html) — defining kinds of game objects as data instead of as code, and the trade-off between data in code and data loaded at runtime.
- [Kelley, Zig `comptime` documentation](https://ziglang.org/documentation/master/#comptime) — generating specialized code from compile-time data tables.

# Answers

## A. Compile-time tables

The table is a `comp` value in source. Loops over it run during compilation, so each upgrade becomes its own straight-line code (or its values are constants inlined where used). No lookup blocks at runtime; changing a price means rebuilding and running `--place` again.

```flang
comp Upgrade = struct { id: str, name: str, base_price: i32, growth: f64, effect: Effect };

comp UPGRADES = [
    Upgrade { id = "tank", name = "Oxygen Tank", base_price = 50, growth = 1.15, effect = .MaxOxygen(20) },
    Upgrade { id = "fins", name = "Fins", base_price = 120, growth = 1.25, effect = .SwimPower(2) },
];

fn open_shop(p: df.Player) {
    @for u in UPGRADES {                  // provisional spelling; unrolled: one menu item per upgrade
        add_shop_item(p, u.name, price_of(p, u));
    }
}
```

## B. Runtime tables

The table is built into DF lists and dictionaries when the plot starts (from source, or edited in game by the owner). Code reads it with lookups, so the code stays the same size however many upgrades exist, and data can change without placing code again.

## C. Both: compile-time definitions, runtime copy where needed

Definitions live in source (A), and the compiler also generates the runtime table for code paths that must index by a runtime value, such as "the upgrade in the slot the player clicked".

# Selected answer

C. Game data tables are defined in source and expanded at compile time; the compiler also generates a runtime copy (DiamondFire lists and dictionaries) where code must look up an entry by a runtime value. How the runtime copy is requested or inferred remains open.
