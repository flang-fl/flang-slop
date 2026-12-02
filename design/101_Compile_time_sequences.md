# Question

How is a fixed sequence of compile-time values, such as a table of upgrades, written and typed?

[Question 086](086_Where_game_data_tables_live.md) chose tables defined in source and expanded at compile time. flang has no sequence value yet: no literal like `[a, b, c]` and no type for "several values of `T`". Compile-time code can already use structs, unions, `comp mut` locals and loops, so a sequence type mostly needs a literal, a length, indexing (`xs[i]`, 0-based like `DfList`, [Question 085](085_DiamondFire_lists_and_dictionaries.md)) and iteration. Syntax below is provisional.

# Research

- [Zig language reference: arrays](https://ziglang.org/documentation/master/#Arrays) — `[_]T{ a, b }` with the length in the type (`[2]T`); compile-time arrays can be concatenated (`++`) and built in `comptime` blocks.
- [The Rust Reference: array types](https://doc.rust-lang.org/reference/types/array.html) and [slice types](https://doc.rust-lang.org/reference/types/slice.html) — `[T; N]` with the length in the type, and `[T]` for "any length", used through references.
- [OCaml manual: lists](https://ocaml.org/manual/5.2/coreexamples.html#s%3Abasic-structures) — `[a; b; c]`, an immutable linked list whose type does not include the length.
- [Question 055](055_Generic_type_model.md) — generic types written with explicit compile-time parameters (`DfList(T)`); [Question 099](099_Reading_list_and_dictionary_elements.md) — indexing syntax.

# Answers

## A. `[a, b, c]` of type `List(T)`, length not in the type

An immutable compile-time list. `List(T)` is a compile-time-only type (like `str` and `i32`); `len`, `xs[i]`, `xs ++ ys`, and building one in a `comp mut` with `push`.

```flang
comp UPGRADES: List(Upgrade) = [
    Upgrade { id = "tank", name = "Oxygen Tank", base_price = 50 },
    Upgrade { id = "fins", name = "Fins", base_price = 120 },
];
comp N = UPGRADES.len();
```

## B. Arrays with the length in the type: `[N]T` / `Array(T, N)` (Zig, Rust)

As A, but the type records the length, so a function can require exactly 3 entries. More precise, more to write; the length is usually irrelevant for data tables.

## C. As A, but the literal is a built-in call: `@list(a, b, c)`

No new bracket syntax: `[` keeps meaning only indexing. More verbose.

## D. No sequence type: tables are struct values with one field per entry

`comp UPGRADES = struct { tank: Upgrade = ..., fins: Upgrade = ... }`, iterated over its fields. Entries get names for free, but order and counting rely on struct reflection.

# Selected answer

**A.** A compile-time sequence is written `[a, b, c]` and has type `List(T)`, a compile-time-only type whose length is not part of the type. It is immutable; it offers its length, 0-based indexing `xs[i]`, concatenation, and can be built up in a `comp mut` binding.
