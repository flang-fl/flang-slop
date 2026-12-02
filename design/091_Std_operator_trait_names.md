# Question

What are the standard library's operator and comparison traits called?

[Question 088](088_Operator_traits_and_comparisons.md) chose Rust's layering (partial and total equality and order) but left the names open. The MVP std currently uses Rust's names, marked provisional: `Add`, `Sub`, `Mul`, `Div`, `Rem`, `Neg`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, with members `add`, `eq`, `ne`, `partial_cmp`, `lt`, `le`, `gt`, `ge`, `cmp`. Names appear in every `impl` and in error messages ("`Big` does not implement `df.Mul(DfString)`"), so they are read far more often than written.

# Research

- [Rust `std::ops`](https://doc.rust-lang.org/std/ops/index.html) and [`std::cmp`](https://doc.rust-lang.org/std/cmp/index.html) — one trait per operator, named after the operation; `Partial*` for relations that may be undefined (NaN).
- [Haskell 2010 report, §6.3 (standard classes)](https://www.haskell.org/onlinereport/haskell2010/haskellch6.html#x13-1270006.3) — `Eq`, `Ord`, `Num`: arithmetic grouped into one class rather than one per operator.
- [Swift `Equatable`](https://developer.apple.com/documentation/swift/equatable), [`Comparable`](https://developer.apple.com/documentation/swift/comparable), [`AdditiveArithmetic`](https://developer.apple.com/documentation/swift/additivearithmetic) — adjective names ("-able") for what a type can do; arithmetic grouped by algebraic structure.
- [.NET generic math](https://learn.microsoft.com/en-us/dotnet/standard/generics/math) and [`IAdditionOperators<TSelf, TOther, TResult>`](https://learn.microsoft.com/en-us/dotnet/api/system.numerics.iadditionoperators-3) — one interface per operator, named after the operator, with operand and result types as parameters (the same shape as flang's `Add(Rhs, Out)`).
- [Kotlin operator overloading](https://kotlinlang.org/docs/operator-overloading.html) — no traits: a function named `plus`, `times`, `compareTo` marked `operator`.
- [Question 092](092_Ordering_representation.md): the ordering type; [Question 096](096_How_the_compiler_finds_operator_traits.md): how the compiler recognizes these traits.

# Answers

## A. Rust's names, as now

`Add`, `Mul`, `Neg`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`. Familiar to Rust users; the `Partial` prefix states the NaN caveat in the name.

```flang
impl df.PartialOrd { inline fn partial_cmp(self: Self, other: Self) -> Ordering { big_cmp(self, other) } }
```

## B. Rust's arithmetic names, plainer comparison names

`Add`, `Mul`, … unchanged; `Equality`, `TotalEquality`, `Ordered`, `TotalOrder` (or similar) instead of `PartialEq`/`Eq`/`PartialOrd`/`Ord`, so the partial trait reads as the ordinary one and the total one as the stronger promise.

## C. Ability adjectives (Swift-style)

`Addable`, `Multipliable`, `Negatable`, `Equatable`, `Comparable`, with the total versions as `TotallyEquatable`/`TotallyComparable` or similar.

## D. Grouped traits

A few larger traits instead of one per operator: `Arithmetic` (`+ - * /`), `Equatable`, `Comparable`. Fewer `impl` blocks for number-like types, but a type cannot have `+` without `-`, and mixed operands ([Question 090](090_Mixed_operand_operators.md)) would apply to the whole group.

# Selected answer

**B, with names chosen.** The arithmetic traits keep Rust's names: `Add`, `Sub`, `Mul`, `Div`, `Rem`, `Neg`. The comparison traits are `Equality` (`==`, `!=`), `TotalEquality`, `Order` (`<`, `<=`, `>`, `>=`) and `TotalOrder`, so the partial trait reads as the ordinary one and `Total` marks the stronger promise. Their members are `eq` (with `ne`), `compare` on `Order` and `total_compare` on `TotalOrder`, which keeps the two orders' members distinct when a type implements both ([Question 032](032_Inherent_vs_trait_member_lookup.md)). The names of `Order`'s per-operator members (now `lt`, `le`, `gt`, `ge`) remain open.
