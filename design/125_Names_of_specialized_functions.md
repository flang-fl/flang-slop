# Question

What is the DiamondFire function called when one flang function compiles to several?

A function compiles to one DiamondFire function per specialization: once per value of its `comp` parameters, and once per concrete type of each `impl Trait` parameter ([Question 113](113_Where_impl_Trait_may_appear.md)). Today the first specialization takes the plain name and each later one gets a number, in the order the compiler meets the calls:

```flang
fn try_cast(p: df.Player, spell: impl Spell) { ... }

try_cast(p, Dash { power = 2 });   // `try_cast`
try_cast(p, Mend { amount = 4 });  // `try_cast 2`
try_cast(p, Leap { height = 2 });  // `try_cast 3`
```

Existing names in the output, all from `specialize_as` in `sema.rs` and `split.rs`:
- a function's own name (`try_cast`);
- methods named after their type (`Dash.cost`), standard-library functions prefixed `df.` (`df.Big.add`);
- ` 2`, ` 3`, ... when a name is already taken, which is what specializations get today;
- `~1`, `~2`, ... for the pieces of a code line too long for the plot ([Question 104](104_Long_DiamondFire_code_lines.md)).

The numbered names have two problems:
- **Unreadable:** `try_cast 3` doesn't say which spell it is for. Someone reading the plot, or a DiamondFire error naming the function, can't tell.
- **Unstable:** the number depends on call order. Adding one call above the others renames every specialization after it. `flang place` keys the lines it placed by name, and it deletes lines whose names are gone. So every renamed specialization is broken and placed again, even though its code did not change.

On DiamondFire, a function's name is any text: Hypercube trims names to 10,000 characters. The name is shown on the function's sign, so a long name is cut off there. The exact cut-off still needs checking in game.

# Research

- [Hypercube `NamedCodeItem`](https://github.com/MCDiamondFire/diamondfire/blob/64d25a315e27bff873ef5f9c113839a6fcf7d2f5/hypercube.core/src/main/java/com/mcdiamondfire/code/compiler/item/NamedCodeItem.java): a code item's name is trimmed to 10,000 characters (`MAX_NAME_LENGTH`).
- [Rust RFC 2603, symbol name mangling v0](https://rust-lang.github.io/rfcs/2603-rust-symbol-name-mangling-v0.html): Rust's symbol names encode the generic arguments of each monomorphized function, so that every instance has a distinct name that a demangler turns back into `try_cast::<Dash>`. The RFC's goals include names that decode losslessly and stay the same when unrelated code changes.
- [Itanium C++ ABI, mangling](https://itanium-cxx-abi.github.io/cxx-abi/abi.html#mangling): the scheme most C++ compilers use. Compact and complete (`_Z8try_castI4DashEvv`), but unreadable without a demangler.
- [Swift mangling](https://github.com/swiftlang/swift/blob/main/docs/ABI/Mangling.rst): another compact, complete encoding with substitutions for repeated parts.
- These schemes target linkers, which never show names to people. A DiamondFire name is read on the plot, and no demangler runs there.
- [Question 104](104_Long_DiamondFire_code_lines.md): the `~N` names of split lines. [Question 113](113_Where_impl_Trait_may_appear.md): `impl Trait` parameters.

# Answers

In every option, only the parameters that make specializations differ appear in the name: `comp` parameters and `impl Trait` parameters, in parameter order. A function with neither keeps its plain name. A collision that is still left (two types named `Dash` in different files) still gets ` 2`.

## A. Numbers, as today

`try_cast`, `try_cast 2`, `try_cast 3`. Short, but unreadable and unstable, as described above.

## B. Arguments in flang syntax

The specializing arguments in parentheses, as they would be written in flang: types by name, compile-time values as literals.

```flang
fn pad(comp width: i32, text: DfString) -> DfString { ... }
fn combo(p: df.Player, first: impl Spell, second: impl Spell) { ... }

try_cast(p, Dash { power = 2 });                     // `try_cast(Dash)`
combo(p, Leap { height = 2 }, Dash { power = 1 });   // `combo(Leap, Dash)`
pad(5, name);                                        // `pad(5)`
```

A method keeps its type's prefix (`Inventory.fill(Dash)`), and the standard library its `df.` prefix.

Readable and stable: a name only changes when the specialization's own arguments change. Names grow with the arguments, though: `combo(df.Option(Leap), df.Option(Dash))`.

## C. B, with a hash when too long

As B, but a name longer than a limit (say 40 characters, to be checked on a sign) keeps its function name and replaces the arguments with a short hash of the full name: `combo#3fa2`. The hash comes from the full name, so it is stable too. `flang build --print` would show the full name next to it.

## D. Hash only

Every specialization is `name#hash`: `try_cast#9c1e`. Short and stable, but no more readable than numbers.

## E. Compact encoding like Itanium or Rust v0

`try_cast$4Dash`, decodable by a `flang demangle`. Complete and short-ish, but it needs a tool to read, and no linker or debugger here needs the precision.

## F. Recommendation

C: B's readable names in the common case, stable across builds so `flang place` keeps unchanged lines in place, and bounded in length. The limit should be what a function sign shows without cutting.

# Selected answer

**B, without C's hash.** Chosen 2026-12-13. The user's words: "Use B, plain names". A specialized function is named after its specializing arguments in flang syntax, in parameter order: `try_cast(Dash)`, `combo(Leap, Dash)`, `pad(5)`. Names are not shortened however long they get. A function with no `comp` or `impl Trait` parameters keeps its plain name, and a name that is still taken gets ` 2`.
