# Question

How is an element of a `DfList(T)` or `DfDict(K, V)` read, and what happens when it is not there?

[Question 085](085_DiamondFire_lists_and_dictionaries.md) chose typed, 0-based collections. On DiamondFire, `GetListValue` with an index outside the list, or `GetDictValue` with a missing key, does not fail: the result is a placeholder (0 for a list read). A check first costs one more block (`ListLength` and a comparison, or the `DictHasKey` condition). flang has no indexing syntax yet (`xs[i]`). [Question 097](097_Optional_values.md) gives `Option(T)` and `?`. Syntax below is provisional.

# Research

- [Rust slices: `get`](https://doc.rust-lang.org/std/primitive.slice.html#method.get) and [`Index`](https://doc.rust-lang.org/std/ops/trait.Index.html) — `xs[i]` panics when out of range; `xs.get(i)` returns `Option<&T>`. Maps: `map[&k]` panics, `map.get(&k)` returns `Option`.
- [Python: subscriptions](https://docs.python.org/3/reference/expressions.html#subscriptions) — `xs[i]` raises `IndexError`, `d[k]` raises `KeyError`; `d.get(k, default)` returns a default.
- [Lua 5.4 reference manual, §2.1](https://www.lua.org/manual/5.4/manual.html#2.1) — reading a missing key or index gives `nil`, silently (DiamondFire's model).
- [Go specification: index expressions](https://go.dev/ref/spec#Index_expressions) — out-of-range slice index panics; a missing map key gives the element type's zero value, and `v, ok := m[k]` reports presence.
- [Question 064](064_Cross_target_semantics.md) — an ordinary operation means the same on every target; [Question 056](056_Effects_and_failure.md) — recoverable failures are explicit values.

# Answers

## A. `get` returns `Option(T)`; no unchecked read (Rust's `get`)

Every read says what happens when the element is missing. Each read costs the check (one or two blocks more), unless the compiler can prove the index is in range (a `for` loop over the list).

```flang
match levels.get(upgrade) { .Some(n) => n, .None => 0 }
fn cost(i: DfNum) -> df.Option(DfNum) { .Some(prices.get(i)? * 2) }
```

## B. Both: `get` returns `Option(T)`, and `xs[i]` is an unchecked read

`xs[i]` and `d[k]` are one block each and give DiamondFire's placeholder when the element is missing (documented as unspecified, not an error); `get` is the checked form. Fast where the program knows the element exists, but a wrong index reads a silent 0.

## C. Both, with `xs[i]` stopping the program when missing (Rust's `Index`, Python)

As B, but `xs[i]` checks and ends the event with an error message when the element is missing. Same meaning everywhere; every indexed read pays for the check.

## D. A read with a default

`levels.get_or(upgrade, 0)`: no optional, no failure; the default is returned when missing. On DiamondFire a missing-key check plus the read. Can be combined with A or B.

# Selected answer

**B.** `xs.get(i)` and `d.get(k)` return `Option(T)` (so `?` applies). `xs[i]` and `d[k]` are unchecked reads: one block on DiamondFire, and when the element is missing the result is unspecified (DiamondFire's placeholder), not an error.
