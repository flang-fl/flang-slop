# Question

How is the DiamondFire standard library divided into sub-files, and how do programs reach them?

**Today:** `@import("df")` gives one namespace holding everything:
- players, menus and icons;
- numbers, `Big` and floats;
- lists, dictionaries and storage handles;
- the operator traits;
- about 150 events.

It is assembled from `df_core.fl`, `df_float.fl` and the generated `df_events.fl`. Entities ([Question 105](105_DiamondFire_entity_types.md)) will add dozens of types and traits. You asked (2026-12-02) for sub-files such as `df.events`, `df.entities` and `df.player`, which programs import and alias as needed.

Already decided:
- **Files are namespaces:** a source file is an importable namespace ([Question 023](023_Compilation_unit_size.md), [Question 026](026_File_as_zero_sized_struct.md)).
- **Roots can re-export:** a root file may import other files and re-export them under its own namespace ([Question 022](022_Conditional_module_files.md), [Question 024](024_File_import_visibility.md)).
- **Spelling is open:** the exact spelling of imports and re-exports is still undecided.

So `df` can expose sub-files as members (`df.entities`). Two things are open:
1. Does `df` keep today's flat names (`df.Join`, `df.Player`) as well?
2. How is a sub-file imported on its own?

Possible sub-files, from the current std's sections: `events`, `entities`, `player` (players, selection, menus, icons), `game`, `math` (numbers, `Big`, floats), `collections` (lists, dictionaries), `storage` (handles). The operator traits and `Option` stay in the root, since every program uses them.

# Research

- [Rust reference: `use` declarations and re-exports (`pub use`)](https://doc.rust-lang.org/reference/items/use-declarations.html) — the "facade" pattern: a crate re-exports items from internal modules at its root, so both `crate::Item` and `crate::module::Item` work.
- [Python standard library: `os` and `os.path`](https://docs.python.org/3/library/os.path.html) — a sub-module reachable as an attribute of its parent and importable by itself (`import os.path as p`).
- [Zig: `@import` and `std`](https://ziglang.org/documentation/master/#import) — the closest model to flang's: `std` is a struct whose fields are other files (`std.mem`, `std.fs`), aliased with `const mem = std.mem;`.
- [Question 022](022_Conditional_module_files.md), [Question 023](023_Compilation_unit_size.md), [Question 024](024_File_import_visibility.md), [Question 026](026_File_as_zero_sized_struct.md).

# Answers

In every option, a sub-file is a member of `df` and can be aliased (`comp ents = df.entities;`). `@import("df/entities")` spells importing a sub-file directly, and is illustrative.

## A. Sub-files, with `df` also keeping everything flat

`df` re-exports each sub-file (`df.entities`) and each sub-file's members (`df.ItemDisplay`). Existing programs (`df.Join`, `df.Player`) keep working. A program that wants a short name aliases the sub-file.

```flang
comp df = @import("df");
comp ev = df.events;
fn on_click(e: ev.ClickEntity) { ... }       // or df.ClickEntity
```

Nothing breaks, and the sub-files are there for whoever wants them. But `df` stays one large namespace, and its completion list grows with every sub-file.

## B. Sub-files only

`df` holds the sub-files plus a few names every program uses (`Option`, the operator traits, `DfNum` conversions). Everything else is reached through a sub-file: `df.events.Join`, `df.player.Player`, `df.entities.ItemDisplay`. Existing programs and examples are updated once.

```flang
comp df = @import("df");
comp ev = df.events;
comp ent = df.entities;
fn on_join(e: ev.Join) { let p = e.player(); ... }
let shown: ent.ItemDisplay = ent.spawn_item_display(spot, head);
```

Each namespace stays small and focused, and the name says where a thing lives. The cost is longer names, or an alias per sub-file at the top of a program.

## C. Small flat core, sub-files for the large families

The names nearly every program uses stay flat in `df`: players, numbers, `Big`, lists, storage handles. The large, specialised families become sub-files only: `df.events`, `df.entities`, and later sounds and particles.

```flang
comp df = @import("df");
comp ev = df.events;
fn on_join(e: ev.Join) { let p: df.Player = e.player(); ... }
let shown = df.entities.spawn_item_display(spot, head);
```

This is a middle ground: everyday code stays short and the big families get their own namespaces. The line between "core" and "family" is a judgement call that might move over time.

# Selected answer

**C.** The names nearly every program uses stay flat in `df`. The large, specialised families are sub-files reached only through their namespace: `df.events`, `df.entities`, and later families such as sounds and particles. Programs alias a sub-file as needed (`comp ev = df.events;`). Which names count as core is decided per family as the std grows.
