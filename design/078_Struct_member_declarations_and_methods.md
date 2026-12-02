# Question

Where are a struct's functions declared, and how does `value.name(args)` find them?

The DiamondFire standard library needs `player.send(message)` and `event.player()`. [Question 026](026_File_as_zero_sized_struct.md) already treats a file as a zero-sized struct with a namespace of declarations, and [Question 076](076_Struct_declaration_and_construction_syntax.md) selects `comp Name = struct { ... }`. Method declaration and call rules are not decided. Syntax below is provisional.

# Research

- [Zig language reference: structs](https://ziglang.org/documentation/master/#struct) — a Zig struct body contains fields and declarations; `value.method()` calls a declaration whose first parameter has the struct's type. This matches flang's file-as-struct model directly.
- [Rust Reference: implementations](https://doc.rust-lang.org/reference/items/implementations.html) — methods live in separate `impl` blocks, which can be added away from the type declaration and are also how traits are implemented.
- [D language: uniform function call syntax](https://dlang.org/spec/function.html#pseudo-member) — any free function can be called as `a.f(b)` when its first parameter accepts `a`.
- [Question 030](030_Trait_witness_binding.md) and [Question 032](032_Inherent_vs_trait_member_lookup.md) — trait witnesses and inherent members must coexist with whichever rule is chosen.

# Answers

## A. Declarations inside the struct body

```flang
comp Player = struct {
    uuid: DfString,
    inline fn send(self: Player, message: DfStyled) { /* ... */ }
}
p.send("hi"); // Player.send(p, "hi")
```

A struct body holds fields and declarations; `Self` names the struct. `value.f(args)` calls declaration `f` with `value` as the first argument. Consistent with files as structs, but all inherent members must be written where the type is declared.

## B. Separate `impl` blocks

Fields in `struct { ... }`, functions in `impl Player { ... }`. Members can be added elsewhere, with rules needed for where an `impl` may appear.

## C. Uniform call syntax over free functions

Any function in scope whose first parameter accepts the receiver can be called with dot syntax. This needs no new declaration form, but lookup depends on what is in scope.

# Selected answer

Pending. The MVP compiler implements A provisionally, including `Self` inside struct bodies and compile-time `comp` members such as an event's `df_event` name.
