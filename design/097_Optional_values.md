# Question

How does flang express a value that may be absent, such as a partial comparison's result ([Question 092](092_Ordering_representation.md): an optional `Ordering`, absent when unordered), a list lookup that misses, or a player who has left?

flang has no null and no optional type yet. [Question 045](045_Enums_and_tagged_unions.md) gives tagged unions with exhaustive matching, and [Question 052](052_Union_payload_access.md) requires a successful pattern to read a payload, so an optional could be an ordinary union. The question is whether it is only that, or also gets syntax and checking of its own. Syntax below is provisional.

On DiamondFire there is no null either. An optional `DfNum` needs a tag beside the number (two variables), unless the compiler can use a value the payload never takes ([Question 049](049_Union_tag_representation.md) lets it choose a compact encoding).

# Research

- [Hoare: *Null References: The Billion Dollar Mistake* (QCon London 2009)](https://www.infoq.com/presentations/Null-References-The-Billion-Dollar-Mistake-Tony-Hoare/) — the inventor of the null reference on why making every reference possibly null was a mistake.
- [Haskell 2010 report, §6.1.8 (`Maybe`)](https://www.haskell.org/onlinereport/haskell2010/haskellch6.html#x13-1250006.1.8) — `data Maybe a = Nothing | Just a`: an ordinary data type, no special syntax.
- [Rust `std::option`](https://doc.rust-lang.org/std/option/) — `Option<T>` is an ordinary enum, with the `?` operator for early return and a guaranteed compact representation for some payloads.
- [Swift `Optional`](https://developer.apple.com/documentation/swift/optional) — an ordinary enum with heavy sugar: `T?`, `nil`, optional chaining `a?.b`, `if let`, and `??`.
- [Zig language reference: optionals](https://ziglang.org/documentation/master/#Optionals) — built-in `?T`, `null`, `orelse` and `if (x) |v|` unwrapping; optional pointers use address 0.
- [Kotlin: null safety](https://kotlinlang.org/docs/null-safety.html) — nullable types `T?` checked by the compiler, with smart casts after a null check; no wrapper value.
- [Question 049](049_Union_tag_representation.md) — compact union encodings; [Question 053](053_Union_constructors_as_values.md) — union constructors as values.

# Answers

## A. A standard union, no special syntax (Haskell, Rust)

```flang
comp Option = comp fn(T: type) -> type { union { None, Some: T } };

match a.compare(b) {
    .Some(.Less) => buy(),
    .Some(_) => {},
    .None => df.broadcast("not comparable"),
}
```

Everything follows from unions; only the std is involved. Absence is always visible and always handled by a pattern.

## B. A standard union, plus syntax for it (Swift, Zig)

As A, but `?T` spells `Option(T)`, and a few forms shorten common uses, such as a default value (`x orelse 0`) and a conditional binding (`if a.compare(b) is .Some(o) { ... }`). The type is still an ordinary union; the syntax is sugar.

```flang
fn compare(self: Self, other: Self) -> ?Ordering { ... }
let o = a.compare(b) orelse .Equal;
```

## C. Built-in nullable types (Kotlin)

`T?` is a type of its own with a `null` value; after `if x != null`, `x` has type `T` in that branch. No wrapping or matching, but a second mechanism beside unions, and `??T` (optional of optional) does not exist.

## D. No general optional type

Each API declares its own union (`PartialOrdering = union { Less, Equal, Greater, Unordered }`, `Lookup = union { Missing, Found: T }`). Precise names, no generic machinery, but many near-identical types. Reverses the optional part of [Question 092](092_Ordering_representation.md), answer A.

# Selected answer

**A, qualified.** An optional value is an ordinary standard-library union, `Option(T)` with the alternatives `None` and `Some` (carrying a `T`); it is read through patterns like any union. The only sugar, for now, is Rust's postfix `?`: `x?` gives the `Some` payload, or makes the enclosing function return `None` at once, so it is allowed only in a function that itself returns an optional. There is no `?T` type spelling, `null`, or default operator such as `orelse`. Whether `?` later extends to other unions (such as a result type with an error), and the representation on DiamondFire, remain open.

```flang
fn cheaper(a: Item, b: Item) -> Option(Item) {
    match a.price.compare(b.price)? {
        .Less => .Some(a),
        .Equal, .Greater => .Some(b),
    }
}
```
