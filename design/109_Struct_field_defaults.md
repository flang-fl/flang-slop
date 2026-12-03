# Question

Can a struct field declare a default value, so a struct literal may leave that field out?

Asked 2026-12-03 for particle effects. A DiamondFire particle has up to eight settings, and most of them keep DiamondFire's default:

```flang
comp particles = df.particles;
comp BLOOD = particles.dust("#FF0000") { amount = 20, spread_h = 1, spread_v = 2 };
// size, size_variation, color_variation keep their defaults
```

**What is already decided** ([Question 076](076_Struct_declaration_and_construction_syntax.md)): `comp Name = struct { field: Type, ... }` declares a struct, and `Name { field = value, ... }` builds one. Question 076 left default fields open. Without defaults, a literal must name every field.

# Research

- [Question 076](076_Struct_declaration_and_construction_syntax.md) (struct syntax), [Question 055](055_Generic_type_model.md) (generics; not implemented yet, which is why each particle type has its own `show` methods), [Question 106](106_DiamondFire_std_sub_files.md) (`df.particles` as a sub-file).
- [Zig: default field values](https://ziglang.org/documentation/master/#Default-Field-Values): `x: i32 = 1234` in a struct declaration. The value must be known at compile time, and an initializer may omit the field. This is the same shape as answer A.
- [Rust RFC 3681: default field values](https://rust-lang.github.io/rfcs/3681-default-field-values.html): proposes `field: T = const_expr` with `Foo { a: 1, .. }` at the use site. Defaults are constant expressions, and the `..` makes omission visible.
- [Swift: memberwise initializers](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/initialization/#Memberwise-Initializers-for-Structure-Types): a stored property with a default value becomes an optional parameter of the generated initializer.
- [Kotlin: default arguments](https://kotlinlang.org/docs/functions.html#default-arguments): defaults on constructor parameters (data classes). Unlike in Zig, a default may be any expression evaluated at the call.
- [OCaml: labelled and optional arguments](https://ocaml.org/docs/labels): records have no defaults. Optional labelled arguments of a builder function (`?(amount = 1)`) serve the purpose instead.

# Answers

## A. `field: T = value`, a compile-time value, omitted freely

A field may be written `name: T = value`. The value must be known at compile time, and is checked against `T` when the struct is declared. A literal that leaves the field out gets the value. Fields without a default stay required.

```flang
comp Opts = struct { a: DfNum = 3, b: DfNum };
let o = Opts { b = 4 };          // a = 3
let p = Opts { a = 1 };          // error: missing field(s) b
```

## B. Like A, but omission is marked at the use site

`Opts { b = 4, .. }`. Without `..`, leaving out a field is an error even if it has a default (Rust RFC 3681). Readers see that defaults apply, at the cost of `..` on every particle.

## C. No field defaults; builder functions instead

Keep every field required. Libraries offer constructor functions with optional settings, or method chains (`particles.dust("#FF0000").amount(20).spread(1, 2)`). No language change, but each setting is a method in the library.

# Selected answer

**A, with qualification.** Chosen 2026-12-03 by approving the particle API above, which leaves fields out.

- A default is evaluated in the struct's own scope, so it may use the parameters of a type-returning `comp fn` (`df.particles.dust(color)`).
- Defaults are compile-time values. Runtime defaults (as in Kotlin) and the use-site `..` marker are not adopted.
- The particle types' `show` and `show_all` methods are interim, chosen 2026-12-03. When generic functions with trait bounds exist (Question 055), `player.particle(effect, at)` will take any particle through a trait.
