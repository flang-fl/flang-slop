# Question

How does code change a value held in plot storage in place, such as adding an item to a player's saved gear list?

Storage handles ([Question 071](071_DiamondFire_global_state_and_atomicity.md)) offer `get` and `set`. `get` returns a copy, so today the only way to change a stored list is to copy it out, change the copy and store it back:

```flang
comp profiles = df.PerPlayer(Profile) { name = "profile", saved = true };

let mut prof = profiles.get(p);   // copies every list in the profile
prof.gear.push("sword");
profiles.set(p, prof);            // and copies them all back
```

On DiamondFire a stored value is already a variable (`<uuid>/profile.gear`), and `AppendValue` can change it directly in one block. [Question 098](098_Changing_a_value_through_a_call.md) gave `mut` access to a caller's variable for the duration of a call; the question is how a handle hands out its variable as such a place. With copy-out/copy-in, another event can also change the stored value between the `get` and the `set` (at a wait), and one of the two changes is lost. Syntax below is provisional.

# Research

- [Racordon, Shabalin, Zheng, Abrahams, Saeta: *Implementation Strategies for Mutable Value Semantics* (JOT 21(2), 2022)](https://www.jot.fm/issues/issue_2022_02/article2.pdf) — Hylo's *subscripts*: a function that, instead of returning a value, *projects* an existing place, which the caller may read or change for the duration of the use.
- [Swift forums: *Modify accessors* (Ben Cohen, 2019)](https://forums.swift.org/t/modify-accessors/31872) — `_modify { yield &storage }`: a property or subscript lends its storage for in-place change, so `dict[k].append(x)` does not copy the array.
- [C# ref returns and ref locals](https://learn.microsoft.com/en-us/dotnet/csharp/language-reference/statements/jump-statements#ref-returns) — a method returns a reference to a storage location (`ref T`), assignable by the caller.
- [Rust `IndexMut`](https://doc.rust-lang.org/std/ops/trait.IndexMut.html) — `v[i] = x` and `map[&k].push(x)` call `index_mut`, which returns `&mut T` into the container.
- [Question 071](071_DiamondFire_global_state_and_atomicity.md) — storage handles and which operations are indivisible; [Question 098](098_Changing_a_value_through_a_call.md) — `mut` parameters; [Question 099](099_Reading_list_and_dictionary_elements.md) — indexing.

# Answers

## A. Place-returning functions: `-> mut T` (Hylo subscripts, C# `ref` returns)

A function whose result type is `mut T` returns a place, not a value: the caller may read it, assign it, call `mut self` methods on it, or pass it as a `mut` argument. Only `inline fn` can return one, and its result must itself be a place (a storage variable, or a field of a `mut` parameter). Handles gain one, provisionally `at`. Each change is a DiamondFire action on the stored variable itself.

```flang
// in the std
inline fn at(comp self: Self, player: Player) -> mut T { @var(T, "{player.uuid}/{self.name}", self.scope()) }

// in a game
profiles.at(p).gear.push("sword");   // one AppendValue on <uuid>/profile.gear
profiles.at(p).levels["speed"] += 1;
add_gear(mut profiles.at(p).gear, "shield");
```

## B. As A, spelled as indexing on the handle

The same mechanism, but a handle's place is reached as `profiles[p]` (for per-player handles) and `round[]` or `round.value` for single ones, using the `index` method that [Question 099](099_Reading_list_and_dictionary_elements.md) introduced for collections, extended so that `index` may return a place.

```flang
profiles[p].gear.push("sword");
coins[p] += 5;
```

## C. Copy out and back only (as now)

No new mechanism: `get`, change, `set`. Explicit about copies, but every change to a stored list copies it twice, and concurrent events can lose updates.

## D. An update function

`profiles.update(p, fn(mut prof: Profile) { prof.gear.push(item) })`: the handle passes its variable to a function as a `mut` argument (Question 098), so no place-returning functions are needed. Requires function values that capture local variables (`item`), which flang does not have yet.

# Selected answer

**B.** A function may return a place instead of a value, written `-> mut T`: the caller may read it, assign it, call `mut self` methods on it, or pass it as a `mut` argument, and each change acts on the place itself (on DiamondFire, the stored variable). A storage handle provides such an `index` function, so `profiles[p]` is player `p`'s stored value: `profiles[p].gear.push("sword")`, `coins[p] += 5`. How a handle without a key (a single game or saved variable) is spelled remains open.
