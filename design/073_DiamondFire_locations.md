# Question

How should DiamondFire locations be constructed, typed, and related to plot or world coordinates?

The prototype has a provisional `DfLocation` type and `df_location(x: i32, y: i32, z: i32)` constructor. It emits a non-block `loc` item with plot-relative `x`, `y`, and `z`, and zero pitch and yaw. This is only a first serializer path for Teleport. Fractional coordinates, orientation, block locations, relative locations, runtime-computed positions, and conversion to other spatial types remain open.

The user proposes a possible two-layer design: an internal DF-native location value, perhaps named `DfLoc`, with a nicer `Location` struct in the DF standard library that wraps it and implements operations through DF actions. The names, wrapper shape, and whether it should be the only public location API are undecided.

# Research

- [Hypercube `LocationSerializer`](https://github.com/MCDiamondFire/diamondfire/blob/4b3f369d19f2993c351660efbc6ce6e5c7fa3cb5/hypercube.core/src/main/java/com/mcdiamondfire/code/compiler/item/serialization/CodeItemSerializers.java) stores a `loc` item with an `isBlock` flag and nested location object.
- [Hypercube `JsonHelper.writeLocation`](https://github.com/MCDiamondFire/diamondfire/blob/4b3f369d19f2993c351660efbc6ce6e5c7fa3cb5/hypercube.core/src/main/java/com/mcdiamondfire/utils/io/json/JsonHelper.java) writes `x`, `y`, `z`, `pitch`, and `yaw`; the server reads them as floating-point values.
- [Hypercube `PlotLocation`](https://github.com/MCDiamondFire/diamondfire/blob/4b3f369d19f2993c351660efbc6ce6e5c7fa3cb5/hypercube.core/src/main/java/com/mcdiamondfire/utils/math/PlotLocation.java) converts between plot coordinates and world coordinates by applying the plot boundary offset.
- [Hypercube `TeleportPlayerAction`](https://github.com/MCDiamondFire/diamondfire/blob/4b3f369d19f2993c351660efbc6ce6e5c7fa3cb5/hypercube.core/src/main/java/com/mcdiamondfire/code/codeblocks/player/playeraction/movement/TeleportPlayerAction.java) accepts a location and exposes rotation and velocity tags.
- [Question 036](036_DiamondFire_native_types.md) covers the general relationship between DF-native and ordinary flang values.

# Answers

## A. One plot-relative DF location type

`DfLocation` always denotes a plot-relative position. Constructors can include orientation, and separate operations can create relative or block locations. This matches the common DF item path, but mixing a world position with a plot position would require explicit conversion elsewhere.

## B. Coordinate space in the type

Use distinct plot, world, block, and relative location types, or a coordinate-space type parameter. Teleport accepts only the applicable location kind. This catches space mistakes but increases the type and conversion surface.

## C. Opaque location values from DF operations

Users obtain locations from DF game values and actions, while a lower-level constructor builds literal items. This keeps ordinary code near DF's runtime model but makes fixed positions and cross-target calculations less direct.

## D. Internal DF location value with a standard-library wrapper

The compiler represents a native DF location value internally. A standard-library `Location` struct wraps it and provides constructors and operations that lower to DF actions. This can keep the compiler-facing value small while allowing a richer, replaceable API. The wrapper still needs rules for coordinate space, orientation, conversion, and whether code may use the internal value directly.

```flang
// Conceptual only; names and syntax are not selected.
struct Location { raw: DfLoc }
```

# Selected answer

Pending. The user has proposed D as a direction, but has not selected the exact representation or API. The MVP compiler's `df.loc(x, y, z)` returns a plot-relative `DfLocation`; constant arguments become a location item and runtime arguments use Set Variable `SetAllCoords`. This is an implementation step, not a selected language rule.
