# Question

How should DiamondFire sound values be constructed and validated in flang?

The prototype has a provisional `DfSound` type and `df_sound(id: str)` constructor. It accepts only a statically known `minecraft:` sound ID listed in the bundled action dump, with pitch and volume set to `1.0` and no variant. Its serialized item version and sound mapping version come from that dump. This is a first Play Sound path, not the final API.

# Research

- [Hypercube `SoundSerializer`](https://github.com/MCDiamondFire/diamondfire/blob/4b3f369d19f2993c351660efbc6ce6e5c7fa3cb5/hypercube.core/src/main/java/com/mcdiamondfire/code/compiler/item/serialization/CodeItemSerializers.java) writes the sound key, pitch, volume, optional variant, and mapping version inside the sound item's data; version 1 uses namespaced keys.
- [Hypercube `PlaySoundAction`](https://github.com/MCDiamondFire/diamondfire/blob/4b3f369d19f2993c351660efbc6ce6e5c7fa3cb5/hypercube.core/src/main/java/com/mcdiamondfire/code/codeblocks/player/playeraction/communication/PlaySoundAction.java) accepts one or more sounds and an optional playback location, with a Sound Source tag.
- [DiamondFire code-item changes](https://www.mcdiamondfire.com/docs/dev/code-item-changes/) explains the move from display names to Minecraft IDs and versioned sound mappings.
- [The bundled action dump](../actiondump.json) lists built-in `soundId` values and the current `snd` and `sound_mapping` versions.
- [Question 036](036_DiamondFire_native_types.md) covers the boundary between DF-native and ordinary flang types.

# Answers

## A. Restrict constructors to known built-in sound IDs

The standard library or compiler validates each ID against the target action dump. This catches typos and supports discoverability, but excludes custom resource-pack sounds unless another escape hatch exists.

## B. Accept any valid namespaced sound key

Constructors accept Minecraft namespaced keys, including custom sounds. Known IDs may be suggested or checked optionally. This supports resource packs but cannot prove that a custom key will play for a given client.

## C. Separate known and unchecked sound constructors

One constructor uses known built-in IDs; another accepts an arbitrary namespaced key. This makes the validation choice explicit while retaining custom-sound support, at the cost of more API surface.

The pitch, volume, variant, dynamic-key, and playback-location APIs remain separate questions under any answer.

# Selected answer

Pending. The MVP compiler's `df.sound(id)` checks `minecraft:` IDs against the action dump and passes other namespaces through unchecked (closest to C); `df.sound_pitched` sets pitch and volume. This is an implementation step, not a selected language rule.
