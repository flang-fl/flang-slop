# Question

When code is parameterized by a compile-time type, such as `comp T: type` or an inferred `<T>` ([Question 055](055_Generic_type_model.md)), must the parameter declare which operations the body may use? And is such a body checked before any call supplies `T`?

In the MVP compiler, a body using `x.send(...)` on a `T` is only checked once a call supplies a concrete `T`. Until then, the compiler, and therefore the editor, knows nothing about `x`. A missing member is reported at the call that instantiates the body, inside the generic code, and an uncalled generic body is never checked at all. Syntax below is provisional.

# Research

- [Wadler and Blott, *How to make ad-hoc polymorphism less ad hoc* (POPL 1989)](https://doi.org/10.1145/75277.75283) — introduces type classes: a constrained type parameter may only use operations its class declares, so generic bodies are checked once, independently of their uses.
- [Rust Reference: trait and lifetime bounds](https://doc.rust-lang.org/reference/trait-bounds.html) — generic bodies are checked against their bounds at definition; calling `x.send()` requires a bound on `T` that provides it.
- [Go specification: type parameter declarations and constraints](https://go.dev/ref/spec#Type_constraints) — constraints are interfaces; the body may only use operations every type in the constraint's type set supports.
- [Zig language reference: compile-time parameters](https://ziglang.org/documentation/master/#Compile-Time-Parameters) and [`anytype`](https://ziglang.org/documentation/master/#Function-Parameter-Type-Inference) — duck typing: a generic body is analyzed only per instantiation, and an uncalled one is not analyzed. Zig's editor tooling ([ZLS](https://github.com/zigtools/zls)) uses a separate approximate analyzer for that reason.
- [Stroustrup and Sutton, *Concepts: The Future of Generic Programming* (P0557R1, 2017)](https://www.open-std.org/jtc1/sc22/wg21/docs/papers/2017/p0557r1.pdf) — C++20 concepts constrain callers, but template bodies are still not checked against the concept (no "definition checking"), a known gap compared with type classes.
- [Questions 025–035](025_Platform_interface_conformance.md) — flang traits as explicit contracts; [Question 018](018_Comptime_if_branch_checking.md) — only the selected `@if` branch is checked, which interacts with bounds when a body branches on `T`.

# Answers

## A. Required bounds, body checked at definition

A type parameter's body may use only the operations of its declared traits; an unbounded `T` supports only operations valid for every type. Bodies are checked once, without a call, and editor completion on `x.` lists exactly the trait's members.

```flang
comp Messageable = trait { fn send(self: Self, message: DfStyled); };

fn greet<T: Messageable>(target: T) {
    target.send("hi");   // allowed: Messageable declares send
    target.heal(4);      // error: `heal` is not part of Messageable
}
```

## B. Optional bounds; bounded parameters checked at definition, unbounded ones per instantiation

Unbounded parameters keep Zig-style duck typing for compile-time metaprogramming, such as building types from `T`; adding a bound opts into definition checking and better errors and tooling.

## C. Bounds checked at call sites only

Bounds document and check callers, as in C++20 concepts, but the body is still checked per instantiation. Better caller errors, but no definition checking and no editor knowledge inside uncalled bodies.

## D. No bounds

The current MVP behavior: duck typing per instantiation, as in Zig.

`@if` on `T` (Question 018) must be reconciled with A and B: a branch taken only for some `T` may need to be checked under the extra knowledge that the condition implies, or be exempt from definition checking.

# Selected answer

Pending. The user expects that, eventually, a compile-time type parameter should have to require a trait or interface, such as one providing `send`, before the body can use that operation; this points towards A or B but is not a selection. The MVP keeps D for now.
