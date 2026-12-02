# Question

Which standard-library traits give a type its operators ([Question 084](084_Operator_overloading.md), answer B), and in particular, how does a type get `<`, `<=`, `>`, `>=` and `==`, `!=`?

Arithmetic is straightforward: one trait per operator (`Add` for `+`, `Sub`, `Mul`, `Div`, `Rem`, and `Neg` for unary `-`). Comparisons are the open part: six operators that are related (`a > b` is `b < a`, `a <= b` is `!(b < a)` for a total order), and which a type can implement more cheaply together than apart. On DiamondFire, `df.Big` computes all four orderings from one comparison function that returns -1, 0 or 1 (17 blocks); each operator is then one more `if` block.

Compound assignment (`a += b`) is assumed to mean `a = a + b` for any type with `Add`, without a separate trait. Syntax below is provisional.

# Research

- [Rust `std::ops`](https://doc.rust-lang.org/std/ops/index.html), [`PartialEq`](https://doc.rust-lang.org/std/cmp/trait.PartialEq.html), [`PartialOrd`](https://doc.rust-lang.org/std/cmp/trait.PartialOrd.html) and [`Ord`](https://doc.rust-lang.org/std/cmp/trait.Ord.html) — one trait per arithmetic operator; ordering through `partial_cmp`/`cmp` returning an `Ordering`, with `lt`/`le`/`gt`/`ge` as overridable defaults. `AddAssign` is a separate trait.
- [Haskell 2010 report, §6.3.2 (the `Ord` class)](https://www.haskell.org/onlinereport/haskell2010/haskellch6.html#x13-1290006.3.2) — `Ord` has `compare` and the four operators, each with a default in terms of the others; an instance defines either `compare` or `<=` (the minimal complete definition).
- [Sutter, *Consistent comparison* (C++ proposal P0515R0, 2017)](https://www.open-std.org/jtc1/sc22/wg21/docs/papers/2017/p0515r0.pdf) — C++20's `<=>`: one three-way comparison from which the compiler rewrites all of `<`, `<=`, `>`, `>=`.
- [Swift `Comparable`](https://developer.apple.com/documentation/swift/comparable) — a type implements only `<` (and `==` through `Equatable`); the other operators are derived.
- [Python data model: rich comparisons](https://docs.python.org/3/reference/datamodel.html#object.__lt__) and [`functools.total_ordering`](https://docs.python.org/3/library/functools.html#functools.total_ordering) — six separate methods, with a helper that derives the rest from one.
- [Question 030](030_Trait_witness_binding.md) — every required trait member needs an explicit witness; [Question 064](064_Cross_target_semantics.md) — the same meaning on every target.

# Answers

## A. One three-way comparison: `Ord` with `cmp`, plus `Eq` with `eq`

`Ord` requires `cmp(self, other) -> Ordering` (less, equal, greater). The compiler rewrites `a < b` to a test of `a.cmp(b)`, like C++'s `<=>`. `Eq` requires `eq` for `==` and `!=`. On DF, `Ordering` would be a number (-1, 0, 1).

```flang
impl Ord { fn cmp(self: Self, other: Self) -> Ordering { ... } }
impl Eq { fn eq(self: Self, other: Self) -> bool { self.m == other.m && self.e == other.e } }
```

## B. One method per operator, with defaults

As Haskell: the trait declares `lt`, `le`, `gt`, `ge` with defaults in terms of each other or of `cmp`, and an implementation provides `cmp` or `lt`, overriding others where it can do better. Most flexible, but needs default trait members (Question 030 only covers required ones).

## C. Only `<` (and `==`); the compiler derives the rest

As Swift: `a > b` is `b < a`, `a <= b` is `!(b < a)`, `a >= b` is `!(a < b)`. One method to write, valid for total orders only (for IEEE floats, `!(b < a)` is wrong when a NaN is involved).

## D. Six separate traits or methods, all required

As Python without the helper: complete control, no derivation, most code to write.

## E. Rust's layering: partial and total comparison, defaults overridable

`PartialEq` (`eq`) gives `==`/`!=`; `PartialOrd` requires `partial_cmp` returning an ordering or "unordered", and provides `lt`/`le`/`gt`/`ge` as defaults a type may override; `Eq` and `Ord` (`cmp`) mark a total order, for sorting and ordered keys. Floats implement only the partial traits, so comparisons with NaN are false. Needs default trait members, an `Ordering` type, and an optional result (on DF: -1, 0, 1, and 2 for unordered, as `f64_cmp` already returns).

```flang
impl PartialOrd { fn partial_cmp(self: Self, other: Self) -> ?Ordering { ... } }
impl Ord { fn cmp(self: Self, other: Self) -> Ordering { big_cmp(self, other) } }
```

# Selected answer

**E.** Comparison follows Rust's layering. A partial-equality trait gives `==` and `!=`; a partial-order trait requires a three-way comparison that can report "unordered" and provides `<`, `<=`, `>`, `>=` as defaults that an implementation may override. Separate total-equality and total-order traits mark types whose values are always comparable (for sorting and ordered keys); floats implement only the partial traits, so every comparison involving NaN is false. Trait names, the representation of the ordering result, and how a total-order trait requires the partial ones remain open.
