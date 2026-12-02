# Question

How do DiamondFire's runtime lists and dictionaries appear in flang?

DiamondFire has list and dictionary values, with Set Variable actions such as `CreateList`, `GetListValue`, `SetListValue`, `InsertListValue`, `PopListValue`, `ListLength`, `SortList`, `CreateDict`, `GetDictValue`, `SetDictValue`, `GetDictKeys`, and `SortDict`. A list can hold any DF value, including other lists and dictionaries, and a list or dictionary can be stored in a saved variable.

Facts that differ from most languages:

- List indices start at 1, and reading an index outside the list returns 0 instead of failing (`GetListValue` notes).
- Elements are untyped: one list can mix numbers, text, and locations.
- Every operation is one code block, and a variable holds a list by value: `a = b` copies.

Motivating use: per-player profiles (owned gear, upgrade levels, statistics), and tables of upgrades defined as data.

# Research

- [Question 036](036_DiamondFire_native_types.md) — DiamondFire-native types (`DfNum`, `DfString`) beside ordinary types, with explicit conversions; [Question 064](064_Cross_target_semantics.md) — an ordinary operation means the same on every target.
- [Question 055](055_Generic_type_model.md) — generic types, which a typed `DfList(T)` would be.
- [Dijkstra, *Why numbering should start at zero* (EWD831, 1982)](https://www.cs.utexas.edu/~EWD/transcriptions/EWD08xx/EWD831.html) — the argument for 0-based indices and half-open ranges, which flang's `0..n` ranges follow.
- [Lua 5.4 reference manual, §2.1 (tables)](https://www.lua.org/manual/5.4/manual.html#2.1) — a widely used language with 1-based sequences and a single untyped table type for both lists and maps.
- [Bagwell, *Ideal Hash Trees* (EPFL, 2001)](https://infoscience.epfl.ch/record/64398) and [Clojure: data structures](https://clojure.org/reference/data_structures) — value-semantics (persistent) collections, the model DF's copy-on-assign lists resemble.

# Answers

## A. Typed DiamondFire-native collections: `DfList(T)` and `DfDict(K, V)`

Native types like `DfNum`: the element type is checked by flang and erased on DF. Indexing in flang is 0-based like the rest of the language, and the compiler adds 1 (folded for constant indices).

```flang
comp Profile = struct {
    gear: DfList(DfString),
    upgrade_levels: DfDict(DfString, DfNum),
}

fn level_of(p: df.Player, upgrade: DfString) -> DfNum {
    profiles.get(p).upgrade_levels.get(upgrade)   // GetDictValue
}

for item in profile.gear { ... }                     // Repeat "ForEach"
```

## B. As A, but indices keep DiamondFire's 1-based numbering

No hidden `+ 1` blocks, and code matches what DF players already know, but flang code on DF would index differently from flang code on other targets.

## C. Ordinary flang arrays, slices, and maps, lowered to DF lists and dictionaries

No separate native collection types. Same meaning on every target (Question 064); out-of-range reads become an error path instead of DF's silent 0, which costs extra blocks per access.

## D. An untyped `DfList` and `DfDict`, with typed reads

Elements are `DfAny`; a read names its type (`list.get(DfNum, i)`), as DF code effectively does today. Fewer type-system requirements, but mistakes surface at runtime.

## Sub-question: structs inside collections

A list of structs (for example a list of `Upgrade`s) can be stored as a list of dictionaries (field name to value), or as one list per field (parallel lists). Dictionaries are easier to inspect in game; parallel lists are fewer blocks per field read.

# Selected answer

A. DiamondFire lists and dictionaries are typed native collections, provisionally `DfList(T)` and `DfDict(K, V)`. Indices are 0-based as elsewhere in flang; the compiler converts to DiamondFire's 1-based indices.

Sub-question: for now, a struct stored in a collection is represented as a dictionary from field name to value. A later opt-in (such as a flag) may store collections of structs as parallel lists for performance.

Qualification (asked while implementing): a struct with a single runtime field, such as `df.Player` (a UUID), is stored as that field's value, not as a one-entry dictionary, so `df.players()` remains DiamondFire's own list. Dictionary keys are text on DiamondFire (`SetDictValue` takes a text key), so `DfDict(K, V)` currently requires `K` to be `DfString`.
