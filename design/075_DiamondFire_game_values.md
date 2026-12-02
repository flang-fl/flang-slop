# Question

How should DiamondFire game values be represented and targeted in flang?

The prototype has a provisional low-level expression `#dfir game_value "UUID" args()` that produces a `DfString` value backed by a DiamondFire `g_val` item targeting `Default`. It can be passed into a DF action, so its value is read at DF runtime. This is a first path for dynamic DF data, not the final source API. The target, lifetime, type family, and relation to stdlib event and player wrappers remain open.

The user pointed out that game-value items have no action `args()` or `tags()`; the current source spelling looks like an action even though the meaningful variable part is its target selection. This is recorded as deferred prototype cleanup in [DEFERRED_CHANGES.md](../DEFERRED_CHANGES.md), without selecting a replacement syntax.

# Research

- [Hypercube `GameValueSerializer`](https://github.com/MCDiamondFire/diamondfire/blob/4b3f369d19f2993c351660efbc6ce6e5c7fa3cb5/hypercube.core/src/main/java/com/mcdiamondfire/code/compiler/item/serialization/CodeItemSerializers.java) serializes a game value item with `type` and `target` fields.
- [Hypercube `UuidValue`](https://github.com/MCDiamondFire/diamondfire/blob/4b3f369d19f2993c351660efbc6ce6e5c7fa3cb5/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/values/gamevalue/values/information/UuidValue.java) returns a target entity's UUID string at runtime.
- [The bundled action dump](../actiondump.json) lists `UUID` with return type `TEXT` and the current `g_val` item version.
- [Question 070](070_DiamondFire_player_representation.md) selects a future stdlib player wrapper around a UUID-containing DF string; game-value access can supply that UUID without deciding the wrapper API.
- [Question 072](072_DiamondFire_event_types.md) selects future stdlib event types; a game value's default target may depend on the active event.

# Answers

## A. Low-level game-value expression

The DF backend exposes game values as typed low-level expressions with an explicit or default target. The standard library can wrap these expressions later. This keeps the target representation visible but exposes DiamondFire naming and targeting details to source code.

## B. Standard-library accessors over internal game values

The compiler has an internal game-value representation. The DF standard library exposes typed accessors on event, player, and game objects. This provides a higher-level API but needs the planned wrapper and event context model before all accessors can be defined.

## C. Implicit properties on event and player values

The compiler treats values such as `event.player.uuid` as primitive properties, lowering directly to DF game values. This is concise but makes property semantics compiler-defined and harder to extend in the standard library.

# Selected answer

Pending. The MVP compiler implements B provisionally: standard-library accessors such as `player.health()` select the player and read `@dfir game_value "Current Health" target "Selection"`. The low-level form now names its target instead of taking `args()`. The user has selected stdlib event and player wrappers in Questions 072 and 070, but has not selected the exact game-value API.
