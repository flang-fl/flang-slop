# Question

Is there a compile-time map, a table from keys to values that compile-time code reads and that runtime code can look up with a runtime key, the way it can index a `List(T)`?

Asked 2026-12-03 for upgrades:

```flang
comp UpgradeId = enum DfString { IncreasedOxygen = "oxygen"; FastSwim = "swim"; };

comp UPGRADES = ...;                 // UpgradeId -> Upgrade, written once

fn max_level(id: UpgradeId) -> DfNum { UPGRADES[id].max_level }   // id known only at runtime
```

**What is already decided:**
- **Sequences** ([Question 101](101_Compile_time_sequences.md)): `[a, b, c]` is a compile-time `List(T)` with length, indexing and concatenation.
- **Runtime indexing** ([Question 103](103_Runtime_copies_of_compile_time_tables.md)): runtime code may index a compile-time sequence with a runtime number. The compiler chooses the runtime form (a list per field, or a comparison chain) and reads only the fields used.
- **Text enums** ([Question 108](108_DiamondFire_enum_runtime_representation.md)): a runtime `enum DfString` value is its option's text, so it can key a DiamondFire dictionary.

Today the closest options are a `List(Upgrade)` searched by its `id` field, or a `match` on the id in each function (`max_level` in the game does this).

# Research

- [Question 101](101_Compile_time_sequences.md), [Question 103](103_Runtime_copies_of_compile_time_tables.md), [Question 086](086_Where_game_data_tables_live.md) (game data tables), [Question 108](108_DiamondFire_enum_runtime_representation.md).
- [Swift: dictionary literals](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/collectiontypes/#Dictionary-Literals): `[key: value, ...]`. A map literal reuses the sequence brackets, with a separator between key and value.
- [Rust `phf` crate](https://docs.rs/phf): maps built at compile time (`phf_map! { "a" => 1 }`) with perfect hashing for runtime lookup. Shows the "compile-time table, runtime key" split.
- [Java `EnumMap`](https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/util/EnumMap.html) and [Zig `std.enums.EnumArray`](https://ziglang.org/documentation/master/std/#std.enums.EnumArray): maps keyed by an enum are stored as an array indexed by the option. Zig's `EnumArray` has a value for every option, so a lookup cannot miss.
- [Elixir: maps](https://hexdocs.pm/elixir/Map.html): `%{key => value}`. An arrow between key and value reads well when keys are expressions (`.Helmet => ...`).

# Answers

## A. A general compile-time map: `Map(K, V)`, written `[k => v, ...]`

A literal with `=>` pairs is a compile-time `Map(K, V)`. Keys are compile-time values that can be compared: `str`, `i32`, enum options. Duplicate keys are a compile error. It offers `m[k]`, `m.get(k) -> Option(V)`, `len`, `keys()`, `values()`, and `@for (k, v) in m` (spelling of the pair loop open).

At runtime, `m[k]` with a runtime key is inferred as in Question 103. For an enum key, `m[k]` is checked at compile time only if the map lists every option. Otherwise runtime code uses `m.get(k)`.

```flang
comp UPGRADES = [
    .IncreasedOxygen => Upgrade { name = "<blue>Increased Oxygen", max_level = 3, ... },
    .FastSwim => Upgrade { name = "<aqua>Fast Swim", max_level = 5, ... },
];
fn max_level(id: UpgradeId) -> DfNum { UPGRADES[id].max_level }
```

## B. Enum tables only: a value for every option

A table keyed by an enum, with an entry required for each option (a missing or extra option is a compile error), so `t[id]` never misses. Same `=>` literal, but typed as `EnumTable(UpgradeId, Upgrade)` (name open). No general maps.

## C. No map type; look a list up by a field

Keep `List(Upgrade)` with the id inside each entry. The std gets `find(UPGRADES, id)` (spelling open), which searches by an `id` field: at compile time a search, at runtime the Question 103 inference. Nothing new in the language, but each value must contain its own key.

# Selected answer

**B, with qualification.** Chosen 2026-12-03. A compile-time enum table, `EnumTable(K, V)`, is written `[.A => a, .B => b]` and has a value for every option of `K`. A missing or repeated option is a compile error, so `t[key]` never misses. There is no general map.

- **Keys for now:** `K` must be something DiamondFire stores as text, which today means an `enum DfString`. The user's note: revisit this limit later.
- **Typing the literal:** `.Option` keys need the type, `comp T: EnumTable(K, V) = [...]`, or a qualified first key, `[K.A => ..., .B => ...]`.
- **Lookups:** `t[.A]` with a known key is the value, at compile time. With a runtime key, the table is read from game variables stored at Plot Startup ([Question 111](111_Stored_compile_time_tables.md)).
- **Methods:** `len()`, and `values()`, a `List(V)` in option order for `@for`.
