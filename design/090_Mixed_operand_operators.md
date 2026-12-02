# Question

Can an operator take operands of two different types, such as `big * 2`, `big * mult` (a `DfNum`) or `2 * big`, and if so, how does a type declare it?

[Question 084](084_Operator_overloading.md) left mixed operands open (its answer D). For incremental games they are common: `coins * 2`, `income * day_bonus`. Without them, every number is converted first (`coins * df.big(2)`), which also costs a conversion call on DiamondFire. Syntax below is provisional.

# Research

- [Rust `std::ops::Mul`](https://doc.rust-lang.org/std/ops/trait.Mul.html) — `Mul<Rhs = Self>`: the right operand's type is a trait parameter, so `impl Mul<f64> for Big` and `impl Mul<Big> for f64` are separate implementations; there is no implicit conversion.
- [Python data model: `__radd__` and reflected operands](https://docs.python.org/3/reference/datamodel.html#object.__radd__) — if the left operand does not support the operation, the right operand's reflected method is tried.
- [Kotlin: operator overloading](https://kotlinlang.org/docs/operator-overloading.html) — `operator fun times(x: Int)` overloads by parameter type; `2 * big` needs an extension on `Int`.
- [Swift: operator methods](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/advancedoperators/#Operator-Methods) — operators are static functions over both operand types, so either side may be the custom type.
- [Question 036](036_DiamondFire_native_types.md) — ordinary and DF numbers convert explicitly; [Question 039](039_Numeric_expression_context.md) — compile-time numeric literals.

# Answers

## A. Same type only, for now

Both operands must be the implementing type; write `coins * df.big(2)`. Simplest; mixed operands can be added later.

## B. The right operand's type is a trait parameter

As Rust: `impl Mul(DfNum) { fn mul(self: Self, other: DfNum) -> Self { ... } }` gives `big * 2.5`; `impl Mul(Big)` gives `big * big`. `2 * big` needs an implementation on `DfNum`'s side.

## C. As B, and the compiler also tries the reflected order

`2 * big` uses `Big`'s `Mul(DfNum)` with the operands swapped, as Python's `__rmul__` but declared once. Only valid for commutative operators; `-` and `/` would need a separate reflected implementation.

## D. Implicit conversion of the other operand

If `Big` has a conversion from `DfNum` (a `From`-like trait), `big * 2` converts `2` first. One implementation per operator, but a hidden conversion call on DF.

# Selected answer

**B.** An operator trait takes the right operand's type as a parameter that defaults to the implementing type, so a type implements, for example, multiplication by its own type and by `DfNum` separately. An operator whose left operand is the other type (`2 * big`) needs its own implementation on that type. There is no implicit conversion and no automatic reflection.
