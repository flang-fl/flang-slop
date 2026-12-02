# Question

How does flang's DiamondFire standard library give entities types? Should spawning an item display give you an `ItemDisplay` that has only the methods that work on item displays, with the shared ones coming from traits such as `Entity` and `Display`?

The std has no entities yet; [Question 070](070_DiamondFire_player_representation.md) gave players a wrapper around their UUID. The diving game needs them right away:
- an item display showing the item;
- an interaction entity as its hitbox, carrying custom tags that describe the item;
- the `ClickEntity` event, to read those tags;
- `Remove`, once the item is grabbed.

**Hypercube's behaviour:**
- **Actions declare their entity kinds.** Each entity action lists the kinds it works with ("Any Mob", "Any Display Entity", "Text Display", "Interaction Entity", "Villager, Wandering Trader", ...), and the action dump includes that list (`icon.worksWith`). In the current dump, 51 entity actions work with any entity, 40 with any mob, 11 with any display entity, and the rest with one or a few kinds.
- **Wrong kinds are ignored silently.** `SetDisplayScaleAction` skips every target that isn't a `Display`, and the other kind-specific actions do the same. So calling a display action on a zombie compiles and runs, and does nothing.
- **Kinds can be checked at runtime.** The condition *If Entity → Is Type* checks an entity's kind.
- **Kinds form a hierarchy.** Paper's API, which Hypercube is built on, arranges entities as interfaces: `Entity` → `Display` → `ItemDisplay`, `TextDisplay`, `BlockDisplay`; `Entity` → `Interaction`; `Entity` → `LivingEntity` → `Mob` → …

Whatever option is chosen, the wrappers cost nothing at runtime. Like `df.Player`, each one is a UUID, and the types exist only at compile time.

# Research

- [Hypercube `SetDisplayScaleAction`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/codeblocks/entity/entityaction/displayentity/common/advanced/SetDisplayScaleAction.java) — skips targets that are not `instanceof Display`. [`SetInteractionSizeAction`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/codeblocks/entity/entityaction/settings/SetInteractionSizeAction.java) declares `setWorksWith("Interaction Entity")`, which is where the dump's `worksWith` comes from.
- [Hypercube `EntityIsTypeAction`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/codeblocks/entity/entityif/conditions/EntityIsTypeAction.java) — the runtime kind check that a narrowing conversion would lower to.
- [Paper API: `org.bukkit.entity.Display`](https://jd.papermc.io/paper/1.21.4/org/bukkit/entity/Display.html) and [`ItemDisplay`](https://jd.papermc.io/paper/1.21.4/org/bukkit/entity/ItemDisplay.html) — the interface hierarchy B would mirror.
- [Wadler and Blott, *How to make ad-hoc polymorphism less ad hoc* (POPL 1989)](https://doi.org/10.1145/75277.75283) — type classes: shared behaviour from a class (trait) with default members, which B uses for `Entity` and `Display`.
- [Leijen and Meijer, *Domain Specific Embedded Compilers* (DSL 1999)](https://www.usenix.org/legacy/events/dsl99/full_papers/leijen/leijen.pdf) — phantom types: a type parameter that exists only to restrict which operations type-check, as C's `kind` does.
- [Question 070](070_DiamondFire_player_representation.md) (players as UUID wrappers), [Question 072](072_DiamondFire_event_types.md) (events as std types made by a compile-time function, the pattern C copies), [Question 094](094_Supertraits.md) (supertraits), [Question 055](055_Generic_type_model.md) (generic parameters in `<>`: decided, not yet implemented).

# Answers

The examples use the diving game. `df.spawn_item_display` and the other names are illustrative.

## A. One `df.Entity` type

Every entity is a `df.Entity`, and every entity action is a method on it. An action used on the wrong kind does nothing, as in DiamondFire itself.

```flang
let shown = df.spawn_item_display(spot, df.item("player_head"));
shown.set_scale(0.6);
shown.set_interaction_size(1, 1);   // compiles; does nothing on a display
```

This is the simplest option and matches DF exactly. Mistakes are silent, though, and the editor's completion offers about 200 methods on every entity.

## B. A type per kind, with traits for the groups (your suggestion)

Each kind is its own type (`ItemDisplay`, `TextDisplay`, `BlockDisplay`, `Interaction`, ...). Traits describe the groups: `Entity` (tags, remove, teleport, ...), `Display: Entity` (scale, billboard, glow, ...), `Mob: Entity`, and so on.
- **Defaults:** each type implements `Entity` by giving its UUID, and gets every shared method from the traits' default members.
- **Spawning** returns the precise type.
- **Unknown entities**, such as the one in `ClickEntity`, are `df.AnyEntity`, which implements only `Entity`. A checked conversion narrows it, lowering to *If Entity → Is Type*.

```flang
let shown: df.ItemDisplay = df.spawn_item_display(spot, df.item("player_head"));
shown.set_scale(0.6);                  // from trait Display
let hitbox: df.Interaction = df.spawn_interaction(spot, 1, 1);
hitbox.set_tag("dive.item", "pearl");  // from trait Entity
// shown.set_size(1, 1);               // error: ItemDisplay has no `set_size`

fn on_click(e: df.ClickEntity) {
    let target = e.entity();           // df.AnyEntity
    match target.tag("dive.item") {
        .Some(id) => { grab(e.player(), id); target.remove(); }
        .None => {}
    }
    match target.as_kind(df.Interaction) {   // Option(df.Interaction)
        .Some(i) => { i.set_size(2, 2); }
        .None => {}
    }
}
```

- **For:** mistakes are compile errors, and completion shows only what works.
- **Against:** many types and implementations to write, generated from the dump in practice. Generic code over "any display" needs bounded generics (`fn glow<D: df.Display>(d: D)`), which the compiler doesn't have yet.

## C. One type with a compile-time kind

`df.Entity(kind)`: the kind is a compile-time value, as the event types are `df.PlayerEvent(name, ...)`. Methods are guarded during compilation, using the dump's `worksWith` (`@if !kind.is_display() { @compile_error(...) }`). Spawning returns `df.Entity(.ItemDisplay)`, unknown entities are `df.Entity(.Any)`, and narrowing works as in B.

```flang
let shown = df.spawn_item_display(spot, df.item("player_head"));   // df.Entity(.ItemDisplay)
shown.set_scale(0.6);
// shown.set_size(1, 1);   // error: `set_size` works with Interaction entities; this is ItemDisplay
```

- **For:** the same checks as B with one type, written once and kept in step with the dump. It's the pattern the std already uses for events.
- **Against:**
  - The kind grouping lives in guards, not traits, so `Display` isn't a bound a user's own types can implement.
  - Completion still lists every method; using a wrong one gives a compile error.

# Selected answer

**B**, a type per entity kind with traits for the groups.

Qualification (user, 2026-12-02): the DiamondFire std should be split into sub-files such as `df.events`, `df.entities` and `df.player`, which programs import and alias as needed. The details are in [Question 106](106_DiamondFire_std_sub_files.md).
