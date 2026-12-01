# Question

How should flang declare a named struct type and construct a value with named fields?

The user chose a compile-time binding for the type and `=` for field values. The prototype uses `:` in field type declarations and `.field` for field reads. Whether an inferred `.{ ... }` constructor exists, whether type aliases are nominal or transparent, and the rules for generated struct types remain open.

```flang
comp Player = struct { uuid: DfString }
let player = Player { uuid = id };
let id = player.uuid;
```

# Research

- [Zig language reference: structs](https://ziglang.org/documentation/master/#struct) — Zig binds an anonymous `struct { ... }` type to a compile-time constant, so type-producing compile-time functions and ordinary named types share one expression model. This is the closest precedent for `comp Player = struct { ... }`, though flang's `comp` semantics are its own.
- [Zig language reference: anonymous struct literals](https://ziglang.org/documentation/master/#Anonymous-Struct-Literals) — Zig can infer a literal's struct type from context and uses named field assignments. This supports considering `.{ uuid = id }` after expected-type inference is specified; it does not require flang to copy Zig's exact spelling or coercion rules.
- [Rust Reference: struct items](https://doc.rust-lang.org/reference/items/structs.html) — Rust's `struct Player { ... }` is a distinct named declaration in its type namespace. This is a concise alternative to binding a type value.
- [Rust Reference: struct expressions](https://doc.rust-lang.org/reference/expressions/struct-expr.html) — Rust constructs named-field values with a type path and field initializers, and its grammar treats struct literals in `if` conditions specially. This is relevant to parsing `Player { uuid = id }` next to flang's block syntax.
- [Question 055](055_Generic_type_model.md) — inferred compile-time type arguments and explicit compile-time values motivate treating types as values available during compilation.
- [Question 026](026_File_as_zero_sized_struct.md) — files are selected to expose struct-like namespaces, but that does not settle user-written struct syntax or type identity.

# Answers

## A. Dedicated named declaration with named-field construction

```flang
struct Player { uuid: DfString }
let player = Player { uuid = id };
```

Short and easy to scan. The declaration could be defined as sugar for a compile-time type binding, but that equivalence would need an explicit rule.

## B. Compile-time type binding with named-field construction

```flang
comp Player = struct { uuid: DfString }
let player = Player { uuid = id };
```

The type uses flang's existing `comp` binding shape and can fit future type-producing expressions. The spelling is longer, and syntax alone does not decide whether repeated evaluation creates fresh nominal types.

## C. Positional struct declaration and construction

```flang
struct Player(uuid: DfString)
let player = Player(id);
```

Compact for a one-field wrapper, but the positional call hides field names at construction and is less consistent with the user's chosen named-field value form.

# Selected answer

**B, with qualification.** Named struct types use `comp Name = struct { field: Type, ... }`. A value names its type and assigns fields with `Name { field = value, ... }`. The user proposed `.{ field = value }` as a later inferred form when the expected struct type is known; that shorthand and its inference rules are pending. The syntax decision does not settle type identity, aliases, default fields, visibility, methods, ownership of fields, or struct layout.
