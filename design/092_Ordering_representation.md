# Question

What type does a three-way comparison return, and how is "unordered" (a NaN) expressed?

[Question 088](088_Operator_traits_and_comparisons.md) chose a partial order whose comparison can report "unordered", and a total order that never does. The MVP std uses `comp Ordering = DfNum;` with -1 less, 0 equal, 1 greater and 2 unordered, for both. That is cheap on DiamondFire (one number, compared with one `if` block) but lets any number through: `partial_cmp` could return 7, and nothing distinguishes the partial result from the total one.

# Research

- [Rust `std::cmp::Ordering`](https://doc.rust-lang.org/std/cmp/enum.Ordering.html) — an enum `Less | Equal | Greater` (with explicit values -1, 0, 1); `partial_cmp` returns `Option<Ordering>`, `None` meaning unordered.
- [Haskell 2010 report, §6.1.8 (the `Ordering` type)](https://www.haskell.org/onlinereport/haskell2010/haskellch6.html#x13-1250006.1.8) — `data Ordering = LT | EQ | GT`.
- [C++ `std::partial_ordering`](https://en.cppreference.com/w/cpp/utility/compare/partial_ordering) and [`std::strong_ordering`](https://en.cppreference.com/w/cpp/utility/compare/strong_ordering) — separate result types for partial and total comparison; the partial one has a fourth value, `unordered`. From [P0515R0](https://www.open-std.org/jtc1/sc22/wg21/docs/papers/2017/p0515r0.pdf).
- [Java `Comparable.compareTo`](https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/lang/Comparable.html) — a plain `int`; only its sign matters.
- [Question 045](045_Enums_and_tagged_unions.md) — enums are closed sets of named values; at runtime they store a compact option identifier (on DF a number), so an enum costs the same as today's DfNum.

# Answers

## A. An enum, and an optional result for the partial comparison (Rust)

`Ordering = enum { less, equal, greater }`; `partial_cmp` returns "an `Ordering` or nothing" (whatever flang's optional type becomes). On DF both lower to a number.

```flang
match price.partial_cmp(budget) {
    .less => buy(),
    .equal, .greater => {},
}
```

## B. Two enums: total and partial (C++)

`Ordering = enum { less, equal, greater }` for `cmp`; `PartialOrdering = enum { less, equal, greater, unordered }` for `partial_cmp`. No optional type needed; the fourth case is named.

## C. A DfNum with named constants, as now

Keep a number (-1, 0, 1, 2) and give the values names (`df.LESS`, …). Cheapest to compile today, but not a closed type, and it ties the std's core traits to the DiamondFire number type.

## D. One enum with an `unordered` case, for both

`Ordering = enum { less, equal, greater, unordered }` everywhere; total orders simply never return `unordered`. One type, but `cmp`'s type no longer says that it is total.

# Selected answer

**A.** A total comparison returns an enum `Ordering` with the options less, equal and greater. A partial comparison returns an optional `Ordering`, where absence means unordered. The options are spelled `Less`, `Equal` and `Greater`. The optional type is the standard union `Option(T)` ([Question 097](097_Optional_values.md)). On DiamondFire both lower to one number.
