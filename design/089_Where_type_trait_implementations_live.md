# Question

Where does a struct type (or other type) declare that it implements a trait, and how are traits themselves declared?

Questions 025–035 settled traits for *files* (`impl PlatformApi for #File { ... }`, explicit witnesses for every required member). Operators ([Question 084](084_Operator_overloading.md)) need the same for *types* such as `df.Big`. Syntax below is provisional.

# Research

- [Rust Reference: implementations](https://doc.rust-lang.org/reference/items/implementations.html) — `impl Trait for Type { ... }` blocks, separate from the type; the orphan rule limits who may write them.
- [Swift: protocols, adding conformance with an extension](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/protocols/#Adding-Protocol-Conformance-with-an-Extension) — conformance in the type declaration or in a later extension.
- [Haskell 2010 report, §4.3.2 (instance declarations)](https://www.haskell.org/onlinereport/haskell2010/haskellch4.html#x10-760004.3.2) — instances live apart from both class and type.
- [Go specification: interface types](https://go.dev/ref/spec#Interface_types) — implicit: a type implements an interface by having the methods; no declaration.
- [Zig language reference: containers](https://ziglang.org/documentation/master/#Containers) — a struct type is a namespace of declarations; flang's `comp Big = struct { ... }` follows this.
- [Question 030](030_Trait_witness_binding.md) — explicit witnesses; [Question 031](031_Trait_witness_lookup_on_files.md) and [Question 032](032_Inherent_vs_trait_member_lookup.md) — witness lookup and collisions with inherent members.

# Answers

## A. Inside the struct body: `impl Trait { ... }`

The type lists its traits where it is defined; witnesses are written inside the block. Traits are declared as `comp Name = trait { ... }`, a value like `struct`.

```flang
comp Add = trait { fn add(self: Self, other: Self) -> Self; };

comp Big = struct {
    m: DfNum,
    e: DfNum,
    impl Add { fn add(self: Self, other: Self) -> Self { ... } }
};
```

## B. Separate blocks: `impl Trait for Type { ... }`

As Rust and as files already do (`impl PlatformApi for #File`). A type can gain a trait in another file, for example a library type gaining a game's trait; needs a rule for who may write which `impl`.

## C. Both

Inside the body by default, and separately when the type is defined elsewhere.

## D. Implicit conformance

A type with a matching `add` method has `Add`, as Go. Conflicts with Question 030 (explicit witnesses) unless operators are a special case.

# Selected answer

**C.** A type can declare a trait implementation inside its own definition, and a separate implementation block can implement a trait for a type defined elsewhere (as files already do). Both forms require explicit witnesses (Question 030). Exact syntax, and any restriction on who may write a separate implementation, remain open.
