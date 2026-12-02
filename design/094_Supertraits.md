# Question

Can a trait require another trait, and how is that written?

[Question 088](088_Operator_traits_and_comparisons.md) chose separate partial and total comparison traits. In Rust, a total order (`Ord`) requires a partial one (`PartialOrd`), so anything that can be sorted also has `<`. The MVP std has no such link: `impl Ord` alone gives no `<`, and nothing checks that `cmp` and `partial_cmp` agree. Supertraits would also let a game trait build on others (a `Currency` trait that requires `Add` and `Ord`). Syntax below is provisional.

# Research

- [Rust Reference: supertraits](https://doc.rust-lang.org/reference/items/traits.html#supertraits) — `trait Ord: Eq + PartialOrd`: implementing `Ord` requires the others to be implemented separately; code bounded by `Ord` may use their members.
- [Haskell 2010 report, §4.3.1 (class declarations)](https://www.haskell.org/onlinereport/haskell2010/haskellch4.html#x10-750004.3.1) — superclasses in the class context: `class Eq a => Ord a`.
- [Swift: protocol inheritance](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/protocols/#Protocol-Inheritance) — a protocol lists the protocols it refines; conforming to the child declares conformance to the parents.
- [Scala 3: given instances and derivation](https://docs.scala-lang.org/scala3/reference/contextual/derivation.html) — type classes whose instances can be derived from others.
- [Question 028](028_Comptime_impl_binding.md) and [Question 029](029_Composite_trait_member_collisions.md) — the combined `impl TraitA + TraitB` view; [Question 082](082_Bounds_on_compile_time_type_parameters.md) — bounds on type parameters (pending).

# Answers

## A. Required, implemented separately (Rust, Haskell)

A trait names its supertraits; implementing it is an error unless the supertraits are implemented too. Each keeps its own `impl` block.

```flang
comp Ord = trait: Eq + PartialOrd { fn cmp(self: Self, other: Self) -> Ordering; };
impl df.Ord { inline fn cmp(self: Self, other: Self) -> Ordering { big_cmp(self, other) } }
// error unless Big also has `impl df.Eq` and `impl df.PartialOrd`
```

## B. Required, and the subtrait may fill them in

As A, but the subtrait may give defaults for its supertraits' members, so `impl Ord { fn cmp ... }` alone also provides `partial_cmp` (as `cmp`, never unordered) unless the type implements `PartialOrd` itself.

## C. Required, implemented together

One `impl Ord { ... }` block holds the witnesses of `Ord` and of everything it requires; there is no separate `impl PartialOrd` for that type.

## D. No supertraits

Traits are independent; the std documents that `Ord` should agree with `PartialOrd`. Combined requirements are written where they are used (`impl Add + Ord`, [Question 028](028_Comptime_impl_binding.md)).

# Selected answer

**A.** A trait may require other traits. Implementing it is an error unless the type also implements each required trait, each in its own implementation block. Code that may use the trait may also use the required traits' members. In the standard library, the total order requires total equality and the partial order. The syntax for declaring requirements, and which other std traits require each other, remain open.
