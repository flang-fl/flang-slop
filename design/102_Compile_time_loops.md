# Question

How is a loop written whose body is repeated once per element of a compile-time sequence in the generated code (unrolled)?

[Question 086](086_Where_game_data_tables_live.md) expands tables at compile time: opening a shop adds one menu item per upgrade, each with its own constant name and price. An ordinary `for` in runtime code becomes a DiamondFire `Repeat`; the loop variable is then a runtime value. Here the loop runs during compilation and its body is emitted once per element, with the element known at compile time in each copy. [Question 017](017_Comptime_if_syntax.md) spelled the compile-time conditional `@if`.

# Research

- [Zig language reference: `inline for`](https://ziglang.org/documentation/master/#inline-for) — a loop unrolled at compile time; the loop variable is compile-time known in each copy.
- [D language specification: `static foreach`](https://dlang.org/spec/version.html#staticforeach) — compile-time iteration that generates declarations or statements.
- [C++ proposal P1306, *Expansion statements*](https://wg21.link/p1306) — `template for (auto x : tuple)`, one instantiation of the body per element.
- [Question 017](017_Comptime_if_syntax.md) — `@if`; [Question 018](018_Comptime_if_branch_checking.md) — checking compile-time branches.

# Answers

## A. `@for`, matching `@if`

```flang
@for u in UPGRADES {
    add_shop_item(p, u.name, price_of(p, u));   // u is compile-time known here
}
```

## B. `inline for` (Zig)

Reuses the `inline` keyword: "expand this at the use site", as for `inline fn`.

## C. Implicit: a `for` over a compile-time sequence always unrolls

No new syntax. The kind of sequence decides: `for x in UPGRADES` unrolls, `for x in a_dflist` becomes a `Repeat`. Shorter, but a loop's cost (one copy per element) is not visible at the loop.

## D. No loop: recursion in `comp fn`s or explicit `@if` chains

Nothing new; generating per-element code is written as a recursive helper. Awkward for the motivating case.

# Selected answer

**A.** A loop unrolled at compile time is written `@for x in sequence { ... }`, matching `@if`: the sequence must be known during compilation, and the body is generated once per element with `x` known at compile time in each copy.
