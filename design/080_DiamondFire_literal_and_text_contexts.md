# Question

When may literals and compile-time values take a DiamondFire-native type from context without an explicit conversion?

[Question 036](036_DiamondFire_native_types.md) requires explicit conversion between already typed ordinary numbers and `DfNum`, and explicitly left open whether an *untyped literal* in a `DfNum` context is allowed. Games are full of constants (`p.heal(4)`, `df.wait(20)`, `p.send("hi")`), so the answer decides how noisy DF code is. Syntax below is provisional.

# Research

- [Go specification: constants](https://go.dev/ref/spec#Constants) — untyped constants take the type required by their context, and only typed values need conversion. This is the closest precedent for literal context without implicit conversion of typed values.
- [Swift `ExpressibleByIntegerLiteral`](https://developer.apple.com/documentation/swift/expressiblebyintegerliteral) — any type may opt in to being written as an integer literal; context selects the type.
- [Question 037](037_Numeric_literal_context.md) — literal spelling selects a family and context selects a concrete type within it.
- [DiamondFire Code Slots](https://mcdiamondfire.com/docs/code-slots/) — DF accepts plain text values where styled text (components) is expected.

# Answers

## A. Literals only

Numeric literals may take `DfNum` from context, and string literals may take `DfString` or `DfStyled`. Named constants and other typed values always need explicit conversion (`df.num(goal)`).

## B. Literals and compile-time strings

As A, and a compile-time `str` value also converts to `DfString`/`DfStyled` implicitly, since the conversion is lossless and free (a constant text item). Numbers still convert explicitly.

## C. Always explicit

Every DF-native value is written with a constructor such as `df.num(4)`. Clear, but noisy.

The separate question of whether `DfString` converts implicitly to `DfStyled` (DF accepts plain text in styled-text slots) belongs under any answer.

# Selected answer

Pending. The MVP compiler implements B provisionally, plus implicit `DfString` to `DfStyled` conversion, and lowers a runtime `if` that chooses between two `str` values to `DfString`.
