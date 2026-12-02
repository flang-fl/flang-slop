# Question

When runtime code indexes a compile-time table by a runtime value, such as "the upgrade in the menu slot the player clicked", how is the table made available at runtime?

[Question 086](086_Where_game_data_tables_live.md) chose compile-time tables with a runtime copy where code looks up an entry by a runtime value, and left open how that copy is requested. On DiamondFire there are no constant lists: a list exists only once a `Create List` block has run (up to 26 values per block), and a game variable keeps it while the plot is loaded. Compile-time values such as `str` and `i32` must become `DfString` and `DfNum` at runtime ([Question 036](036_DiamondFire_native_types.md)).

Options for `UPGRADES[i].base_price` with a runtime `i`:

1. Build the column as a list where it is used: `Create List` with every price, then `Get List Value`: 2 blocks per lookup, no state.
2. Keep the table in a game variable, built once (when first needed, or when the plot starts): 1 block per lookup, but state to initialize.
3. No list: compare `i` against each index (`if i == 0 {...} else if ...`): up to N comparisons, no lists at all.

# Research

- [Zig language reference: `comptime`](https://ziglang.org/documentation/master/#comptime) — compile-time arrays used with a runtime index are emitted as constant data automatically.
- [Bernstein, *Producing good code for the case statement* (Software: Practice and Experience 15(10), 1985)](https://doi.org/10.1002/spe.4380151009) — how a compiler chooses between comparison chains and table lookups for a multiway branch on a runtime value.
- [Rust Reference: constant items vs. static items](https://doc.rust-lang.org/reference/items/constant-items.html) — a `const` is inlined at each use; a `static` is one location that exists once.
- [Question 071](071_DiamondFire_global_state_and_atomicity.md) — game variables and storage handles.

# Answers

## A. Inferred: indexing a compile-time sequence with a runtime value just works

`UPGRADES[i]` with a runtime `i` compiles; the compiler chooses the strategy (a comparison chain for a few entries, a list built at the use for more, possibly cached in a game variable). Each column is a separate list, so reading `.base_price` touches only the price column. Convenient, but the cost of a lookup is not visible in the source.

## B. Explicit conversion to a runtime list: `df.table(UPGRADES)`

Code writes `let ups = df.table(UPGRADES);` to get a `DfList(Upgrade)` (built where it is written; each struct stored as a dictionary, [Question 085](085_DiamondFire_lists_and_dictionaries.md)), then indexes that. Cost visible; no hidden state.

## C. Explicit stored table: a storage handle filled from the compile-time value

`comp ups = df.Table(UPGRADES) { name = "upgrades" };` declares a game variable that holds the runtime copy, built on first use; `ups[i]` reads it. One block per lookup, visible state.

## D. Runtime indexing is an error; match on the index instead

Code must write `@for` over the table with an `if i == k` test per entry. No hidden copies; verbose.

# Selected answer

**A.** Indexing a compile-time sequence with a runtime value is allowed; the compiler chooses how the data exists at runtime (for example a list per field, built where it is used, or a comparison chain for a few entries), and reads only the fields that are used. The cost of such a lookup is therefore not visible in the source.
