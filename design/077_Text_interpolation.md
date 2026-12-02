# Question

How should flang build text from values, such as a DiamondFire message `Score: 5 / 10`?

DiamondFire games format messages constantly. A DF text item can contain the text code `%var(name)`, which DiamondFire replaces with a variable's value when the item is used. Flang needs a source form for combining literal text with values, and a lowering that avoids extra blocks where possible. All syntax below is provisional.

# Research

- [PEP 498: Literal String Interpolation](https://peps.python.org/pep-0498/) — Python's f-strings evaluate `{expression}` parts inside a prefixed string literal and format each value. It is precedent for expressions inside braces, at the cost of reserving `{` in literals.
- [Swift: String Interpolation](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/stringsandcharacters/#String-Interpolation) — Swift interpolates `\(expression)` in every string literal, with no prefix; its interpolation is extensible through `ExpressibleByStringInterpolation`.
- [Kotlin: String templates](https://kotlinlang.org/docs/strings.html#string-templates) — `$name` and `${expression}` in ordinary string literals.
- [Hypercube `AbstractVariableExpression`](https://github.com/MCDiamondFire/diamondfire/blob/4b3f369d19f2993c351660efbc6ce6e5c7fa3cb5/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/expression/types/AbstractVariableExpression.java) — the server resolves `%var(name)` by searching line, local, saved, then game variables, and yields zero when no variable exists. A flang lowering can therefore reference its own line variables directly in text items.
- [Question 068](068_Comptime_named_interpolation.md) — a compile-time template selecting runtime record fields; related but not the same as ordinary string interpolation.

# Answers

## A. Interpolation in ordinary string literals

```flang
let msg = "Score: {score} / {max}";
player.send(msg);
```

`{expression}` parts are evaluated in order. When every part is known during compilation, the result is a compile-time `str`. Otherwise, on DiamondFire, the literal lowers to one text item with `%var(...)` codes for runtime variables; other runtime values are first copied into a temporary variable. A literal brace is escaped as `\{`.

## B. Concatenation only

```flang
let msg = "Score: " + df.text(score) + " / " + df.text(max);
```

No new literal syntax; `+` on text lowers to Set Variable `String`. Every concatenation costs a DF block.

## C. Both

Interpolation for literals, plus `+` for combining text values computed elsewhere.

# Selected answer

**A.** String literals interpolate `{expression}` parts. The exact escape rules, formatting options, and whether interpolated values need a text-conversion trait remain open. On DiamondFire, runtime parts lower to `%var(...)` codes inside a single text item where possible.
