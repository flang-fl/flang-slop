# Question

Can user-defined types, such as a big-number type ([Question 083](083_Large_numbers_on_DiamondFire.md)), give meaning to operators like `+`, `*`, `==`, and `<`? If so, how does a type declare it?

Without it, incremental-game code reads as `coins.add(income.mul(multiplier))` instead of `coins + income * multiplier`.

# Research

- [Rust `std::ops`](https://doc.rust-lang.org/std/ops/index.html) and [`PartialOrd`](https://doc.rust-lang.org/std/cmp/trait.PartialOrd.html) — each operator is a trait (`Add`, `Mul`, …); `a + b` desugars to `Add::add(a, b)`. Only the fixed set of built-in operators can be overloaded.
- [Kotlin: operator overloading](https://kotlinlang.org/docs/operator-overloading.html) — a method marked `operator` with a conventional name (`plus`, `times`, `compareTo`) gives a type an operator.
- [Python data model: emulating numeric types](https://docs.python.org/3/reference/datamodel.html#emulating-numeric-types) — `__add__`/`__radd__` methods, including the reflected form for `2 * x`.
- [Zig: overview, "No hidden control flow"](https://ziglang.org/learn/overview/#no-hidden-control-flow) — Zig rejects operator overloading so that `a + b` never calls a function; big-number code calls methods.
- [Swift: advanced operators, custom operators](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/advancedoperators/) — overloading existing operators and declaring new ones with chosen precedence.
- [Wadler and Blott, *How to make ad-hoc polymorphism less ad hoc* (POPL 1989)](https://doi.org/10.1145/75277.75283) — Haskell's `Num` class: arithmetic operators as type-class methods, so `+` is generic over numeric types.
- Related: [Question 039](039_Numeric_expression_context.md) (exact compile-time arithmetic), [Questions 025–035](025_Platform_interface_conformance.md) (traits), [Question 082](082_Bounds_on_compile_time_type_parameters.md) (bounds on type parameters).

# Answers

## A. No overloading

Operators work only on built-in types; other types use methods. Like Zig, `a + b` never runs user code, so its block cost on DF is always visible.

```flang
coins = coins.add(income.mul(multiplier));
```

## B. Operators through traits

The standard library declares one trait per operator, and implementing it gives the operator. Generic code can require it as a bound (`T: Add`).

```flang
comp Big = struct {
    m: DfNum,
    e: DfNum,
    impl Add { fn add(self: Self, o: Big) -> Big { ... } }
    impl Mul { fn mul(self: Self, o: Big) -> Big { ... } }
    impl Ord { fn cmp(self: Self, o: Big) -> Ordering { ... } }
}

coins = coins + income * multiplier;
if coins >= price { ... }
```

## C. Operators through conventionally named methods

A method marked `operator` with a fixed name (`add`, `mul`, `cmp`) gives the operator, as in Kotlin. Less ceremony than B, but there is no trait to use as a bound.

```flang
comp Big = struct {
    operator fn mul(self: Self, o: Big) -> Big { ... }
}
```

## D. B or C, plus mixed operands

Also allow `big * 2` and `2 * big`: the other operand is converted (e.g. through an explicit `From`-style conversion), or reflected methods are looked up as in Python.

Overloading only ever covers the existing operators and their precedence; declaring new operator symbols is not proposed.

# Selected answer

B. Operators are given meaning through standard-library traits, one per operator (such as `Add`, `Mul`, and an ordering trait for comparisons); implementing the trait gives the type the operator, and generic code can require the trait as a bound. Trait names, and mixed operands such as `big * 2` (D), remain open.
