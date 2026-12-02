# Question

How should flang describe DiamondFire code blocks and code items before serializing templates?

The current prototype constructs JSON for particular actions directly in its Rust backend. The user wants those hardcoded cases to become a general DiamondFire-facing intermediate representation. The following spelling is illustrative, not settled syntax:

```flang
#dfir player_action "SendMessage"
    args($var, $var2)
    tags(Whatever = "WhatEver", ..default);
```

The representation needs to carry the code-block category, action name, ordered argument items, and explicit tags while allowing the target's default tags to be supplied. The meaning and syntax of `$var`, `..default`, and `#dfir` remain open.

# Research

- [Terracotta's `CodeBlock.templateForm`](https://github.com/Owlfroggy/terracotta/blob/c2886431f0fb69362c6e3fa48d64cb4d0bfd05ea/src/compiler/codeBlock.ts) — serializes a block category, action, ordered argument slots, target, and action tags; it also fills omitted tags from the action dump's defaults. This shows the concrete data an IR must preserve without requiring flang to copy Terracotta's source model.
- [Terracotta's code compiler](https://github.com/Owlfroggy/terracotta/blob/c2886431f0fb69362c6e3fa48d64cb4d0bfd05ea/src/compiler/codeCompiler.ts) — turns code lines into block JSON and then gzip/Base64 template payloads. This separates the line representation from item serialization.
- [DiamondFire's code-item changes](https://mcdiamondfire.com/docs/dev/code-item-changes/) — documents per-item version fields and the action dump's version data. An IR should retain enough information for version-aware serialization.
- [Question 019](019_Builtin_sigil.md) — explores built-in spelling, relevant to whether `#dfir` is a literal source form or a compiler-provided interface.

# Answers

## A. Keep action construction private to each backend lowering

Each language operation directly constructs its final DiamondFire template JSON. This is small initially but repeats slot, tag, and version rules across operations and makes the standard library depend on compiler-only special cases.

## B. Add a DiamondFire IR for low-level actions and items

Flang's DiamondFire path has a low-level representation of code blocks, argument items, tags, and defaults. Higher-level code can produce it through a target-specific facility, provisionally sketched as `#dfir`. The backend validates and serializes the IR into templates. Existing hardcoded action construction is migrated to this representation.

## C. Make template JSON the low-level interface

The compiler or standard library constructs the final template JSON directly. This is maximally close to DiamondFire's interchange format but exposes slot numbering, version fields, and serialization details wherever code is generated.

# Selected answer

**B, with qualification:** DiamondFire code generation will use a low-level DF IR capable of expressing actions, ordered arguments, tags, and default tags. The current Rust backend's hardcoded action construction is provisional and should move onto that IR. `#dfir`, `$var`, and `..default` are sketches; their final syntax, type checking, validation source, and exact boundary between flang code and compiler internals remain open. Following [Question 019](019_Builtin_sigil.md), the MVP compiler spells the form `@dfir`, validates it against the bundled action dump, and names a game value's target with `target "..."` instead of `args()`.
