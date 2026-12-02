# Question

How does a function change a value that belongs to its caller, such as `gear.push(item)` adding to a list stored in the caller's variable?

flang has no way to do this yet. Parameters are values: a function receives a copy (on DiamondFire, a list passed to a function or an `inline fn` is copied), so a helper that appends to its parameter changes only its copy. [Question 013](013_Local_binding_mutability.md) gives `let mut` for local variables, and [Question 054](054_Memory_and_aliasing.md) chose ownership and checked borrowing without fixing the details. Lists ([Question 085](085_DiamondFire_lists_and_dictionaries.md)) make this pressing: `push`, `insert`, `remove`, `set` and `sort` all change a list in place, and so would any user helper such as `add_gear(profile, item)`.

On DiamondFire a function parameter can be declared as a *variable* parameter: the function then reads and writes the caller's variable itself, not a copy. The compiler already uses this for return values. So any of the answers below lowers to the same cheap blocks; the question is what the source language says. Syntax below is provisional.

# Research

- [Racordon, Shabalin, Zheng, Abrahams, Saeta: *Implementation Strategies for Mutable Value Semantics* (Journal of Object Technology 21(2), 2022)](https://www.jot.fm/issues/issue_2022_02/article2.pdf) — values never alias; a function may be given exclusive, temporary access to the caller's value (`inout`), which is safe without a borrow checker's lifetimes because the access cannot escape the call. The model of the Hylo language.
- [Swift: in-out parameters](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/declarations/#In-Out-Parameters) — `inout` parameters, passed with `&x` at the call site; `mutating` methods change `self`. Swift's arrays are values (copied on assignment, like DiamondFire lists).
- [Swift ownership manifesto](https://github.com/swiftlang/swift/blob/main/docs/OwnershipManifesto.md) — the "law of exclusivity": while a value is being changed through an `inout` access, nothing else may access it.
- [The Rust book, ch. 4.2: references and borrowing](https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html) — `&mut T` references: first-class values with lifetimes, checked by the borrow checker; can be stored in structs and returned.
- [C# `ref` parameters](https://learn.microsoft.com/en-us/dotnet/csharp/language-reference/keywords/ref) — `ref` marks both the parameter and the argument (`F(ref x)`).
- [Question 054](054_Memory_and_aliasing.md) — ownership and checked borrowing as the base model; [Question 013](013_Local_binding_mutability.md) — `let mut`.

# Answers

## A. `mut` parameters: exclusive access for the duration of the call (Swift `inout`, Hylo)

A parameter marked `mut` refers to the caller's variable for the duration of the call. The argument must be a mutable place (a `let mut` variable, a field of one, a stored value), and the call site marks it. Access cannot outlive the call, so no lifetimes are needed; the compiler checks that the same variable is not passed twice. Methods take `mut self`.

```flang
fn add_gear(mut gear: DfList(DfString), item: DfString) {
    gear.push(item);
}

let mut owned: DfList(DfString) = df.list();
add_gear(mut owned, "sword");   // or `&owned`; call-site marker spelling open
owned.push("shield");           // `push` takes `mut self`; method calls need no marker
```

## B. Mutable references as values (Rust `&mut T`)

`&mut owned` is a value of type `&mut DfList(DfString)` that can be stored, returned and passed on, with lifetimes checked by a borrow checker. Most expressive; much more machinery, and a stored reference has no direct DiamondFire counterpart.

## C. No mutation through calls: return the new value

Functions never change their arguments; `gear = gear.with(item)` returns a new list. Simple and already supported, but every change is written as an assignment, and a helper that changes two things returns a struct of both.

## D. Only built-in operations change places

`push`, `set` and the other std operations change the list they are called on, as a special case for places; user functions cannot. Cheapest to add, but a user helper like `add_gear` cannot be written.

# Selected answer

**A.** A parameter marked `mut` gives the function exclusive access to the caller's variable for the duration of the call; changes are made to the caller's value. The argument must be a mutable place, and the call site marks it (`add_gear(mut owned, "sword")`); a method taking `mut self` needs no marker (`owned.push("shield")`). The access cannot outlive the call, so no lifetimes are involved. On DiamondFire a `mut` parameter is a variable parameter. The call-site marker's spelling remains open.
