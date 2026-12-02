# Question

How should DiamondFire events be represented in flang handlers and exposed to the DF standard library?

The current prototype registers event names as strings and passes a provisional `DF_PLAYER` to player-event handlers. This is only a compiler interface for the early template path. The user wants long-term events defined by the DF standard library as zero-sized structs passed to handlers. Event-specific operations, including cancellation, are functions on those values and lower to the appropriate DF actions. The exact API and lifetime rules are still open.

# Research

- [The bundled DiamondFire action dump](../actiondump.json) contains `PLAYER EVENT` and `GAME EVENT` entries, and the `GAME ACTION` `CancelEvent` operation. It supplies the event and action names for the prototype, but does not prescribe flang's event types.
- [Rust Reference, type layout](https://doc.rust-lang.org/reference/type-layout.html#the-rust-representation) documents zero-sized fieldless structs as one precedent for a distinct type that needs no runtime storage. Flang must specify its own layout and calling rules.
- [Question 065](065_Program_entrypoints.md) selects a compile-time build entry that registers runtime entries; its final context and registration API remain open.
- [Question 070](070_DiamondFire_player_representation.md) selects a separate DF standard-library player wrapper around a UUID, so an event token should not be confused with the player's identity.
- [Question 069](069_DiamondFire_low_level_IR.md) selects the DF IR that event methods may use to emit actions.

# Answers

## A. Compiler-native event objects

The compiler defines special event values and methods for each DF event. This can give direct access to host context, but each method requires compiler support and makes the event API difficult to extend in the standard library.

## B. Standard-library zero-sized event types

The DF standard library defines a distinct zero-sized type for each event. The handler receives its event value. Methods such as `cancel` lower through DF IR to actions on the currently executing event. The type supplies the API and can act as a capability without carrying an event payload in memory.

```flang
// Conceptual syntax, not implemented.
fn on_sneak(event: SneakEvent) {
    event.cancel();
}
```

## C. String event names and ambient operations

Handlers register by event-name strings, and calls such as `cancel_event()` act on the current event without an event value. This is simple to bootstrap but leaves event-specific operations and validity checks implicit.

# Selected answer

**B, with qualification:** DiamondFire events will be defined in the DF standard library as zero-sized struct types and passed to handlers. Event operations, including cancellation, are exposed as functions on those values and lower to DF actions. The exact struct declarations, handler signatures, event-context lifetime, which events can be cancelled, event data access, build-context registration syntax, and relationship to the separate player wrapper remain open. The current string registration and `DF_PLAYER` argument are prototype placeholders, not the intended public model.

**Further qualification (selected while scoping the DiamondFire MVP):** registration names only the handler; the type of the handler's event parameter selects the DiamondFire event, so a registration cannot name a mismatched event. The context is obtained by matching `BuildContext` ([Question 065](065_Program_entrypoints.md)). Method and type names are provisional:

```flang
fn on_join(e: df.Join) {
    e.player().send("Welcome!");
}
// in build: .DiamondFire(plot) => plot.handle(on_join)
```
